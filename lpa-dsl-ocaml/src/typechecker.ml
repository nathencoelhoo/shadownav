(* typechecker.ml - semantic rules for LPA waterfalls, LBO covenants and
   continuation-fund terms. All comparisons are exact integer comparisons
   on 10^6-scaled values. Diagnostic codes are stable API:
     E1xx waterfall   E2xx covenants   E3xx continuation   Wxxx warnings *)
open Ast

type validated = { fund : fund; warnings : diagnostic list }

let err at code message = { severity = Sev_error; at; code; message }
let warn at code message = { severity = Sev_warning; at; code; message }

let sp = Printf.sprintf
let pct = Fixed.to_percent_string
let mult = Fixed.to_multiple_string
let pc = Fixed.of_percent_int
let xc = Fixed.of_multiple_int

let tier_rank = function
  | ReturnOfCapital -> 0
  | PreferredReturn _ -> 1
  | GPCatchUp _ -> 2
  | CarriedInterestSplit _ -> 3
  | ClawbackEscrow _ -> 4

let is_roc = function ReturnOfCapital -> true | _ -> false
let is_pref = function PreferredReturn _ -> true | _ -> false
let is_catchup = function GPCatchUp _ -> true | _ -> false
let is_split = function CarriedInterestSplit _ -> true | _ -> false
let is_clawback = function ClawbackEscrow _ -> true | _ -> false

let check_waterfall add (f : fund) =
  let find_tier p = List.find_opt (fun (lt : tier located) -> p lt.v) f.tiers in
  (match f.tiers with
   | [] -> add (err f.fund_loc "E100" "waterfall block declares no tiers")
   | _ -> ());
  (* Canonical order: ROC < Pref < CatchUp < Split < Clawback, each at most once. *)
  ignore
    (List.fold_left
       (fun prev (lt : tier located) ->
         let r = tier_rank lt.v in
         (match prev with
          | Some (pr, pname) ->
              if r = pr then
                add (err lt.loc "E102"
                       (sp "duplicate tier %s" (tier_name lt.v)))
              else if r < pr then
                add (err lt.loc "E103"
                       (sp "%s must appear before %s" (tier_name lt.v) pname))
          | None -> ());
         match prev with
         | Some (pr, _) when pr >= r -> prev
         | _ -> Some (r, tier_name lt.v))
       None f.tiers);
  if Option.is_none (find_tier is_roc) then
    add (err f.fund_loc "E101" "waterfall must declare a ReturnOfCapital tier");
  if Option.is_none (find_tier is_split) then
    add (err f.fund_loc "E104" "waterfall must declare a CarriedInterestSplit tier");
  (* Per-tier value checks. *)
  List.iter
    (fun (lt : tier located) ->
      match lt.v with
      | ReturnOfCapital -> ()
      | PreferredReturn { rate; _ } ->
          if rate <= 0 || rate > pc 50 then
            add (err lt.loc "E111"
                   (sp "preferred return %s is outside (0%%, 50%%]" (pct rate)))
          else if rate > pc 15 then
            add (warn lt.loc "W111"
                   (sp "preferred return %s is unusually high (market norm is 6%%-12%%)"
                      (pct rate)))
      | GPCatchUp { gp_share; target_carry } ->
          if gp_share <= 0 || gp_share > pc 100 then
            add (err lt.loc "E122"
                   (sp "catch-up GP share %s is outside (0%%, 100%%]" (pct gp_share)));
          if target_carry <= 0 || target_carry >= pc 100 then
            add (err lt.loc "E123"
                   (sp "catch-up target carry %s is outside (0%%, 100%%)" (pct target_carry)));
          if gp_share < target_carry then
            add (err lt.loc "E125"
                   (sp "catch-up GP share %s must be >= target carry %s"
                      (pct gp_share) (pct target_carry)))
      | CarriedInterestSplit { lp; gp } ->
          if lp + gp <> pc 100 then
            add (err lt.loc "E132"
                   (sp "CarriedInterestSplit must sum to 100%% (got %s + %s)"
                      (pct lp) (pct gp)))
          else if lp <= 0 || gp <= 0 then
            add (err lt.loc "E133" "LP and GP shares must both be strictly positive")
      | ClawbackEscrow { holdback } ->
          if holdback <= 0 || holdback > pc 100 then
            add (err lt.loc "E141"
                   (sp "clawback holdback %s is outside (0%%, 100%%]" (pct holdback)))
          else if holdback > pc 50 then
            add (warn lt.loc "W140"
                   (sp "clawback holdback %s exceeds 50%% of carry" (pct holdback))))
    f.tiers;
  (* Cross-tier consistency. *)
  (match (find_tier is_catchup, find_tier is_pref) with
   | Some lt, None ->
       add (err lt.loc "E121" "GPCatchUp requires a PreferredReturn tier")
   | _ -> ());
  (match (find_tier is_pref, find_tier is_catchup) with
   | Some lt, None ->
       add (warn lt.loc "W121"
              "PreferredReturn without GPCatchUp is a hard hurdle: carry accrues only above the hurdle")
   | _ -> ());
  (match (find_tier is_catchup, find_tier is_split) with
   | Some { v = GPCatchUp { target_carry; _ }; loc },
     Some { v = CarriedInterestSplit { gp; _ }; _ } ->
       if target_carry <> gp then
         add (err loc "E126"
                (sp "GPCatchUp target carry %s must equal the CarriedInterestSplit GP share %s"
                   (pct target_carry) (pct gp)))
   | _ -> ());
  (* Structure vs. clawback. *)
  (match (f.structure, find_tier is_clawback) with
   | American, None ->
       add (err f.fund_loc "E150"
              "American (deal-by-deal) carry requires a ClawbackEscrow tier")
   | European, None ->
       add (warn f.fund_loc "W150"
              "no ClawbackEscrow declared; interim carry distributions are unprotected")
   | _, Some _ -> ())

let is_leverage = function
  | MaxTotalLeverage | MaxSeniorLeverage -> true
  | MinInterestCoverage | MinFixedChargeCoverage -> false

let check_covenants add (f : fund) =
  let seen = ref [] in
  List.iter
    (fun (lt : covenant located) ->
      let c = lt.v in
      if List.mem c.metric !seen then
        add (err lt.loc "E200"
               (sp "duplicate covenant %s" (metric_name c.metric)))
      else seen := c.metric :: !seen;
      if is_leverage c.metric then begin
        if c.threshold <= 0 || c.threshold > xc 20 then
          add (err lt.loc "E201"
                 (sp "%s threshold %s is outside (0x, 20x]"
                    (metric_name c.metric) (mult c.threshold)))
        else if c.threshold > xc 10 then
          add (warn lt.loc "W201"
                 (sp "%s threshold %s is unusually loose"
                    (metric_name c.metric) (mult c.threshold)))
      end
      else begin
        if c.threshold < xc 1 || c.threshold > xc 100 then
          add (err lt.loc "E202"
                 (sp "%s threshold %s is outside [1x, 100x]"
                    (metric_name c.metric) (mult c.threshold)))
      end;
      match c.action with
      | CashSweep p ->
          if p <= 0 || p > pc 100 then
            add (err lt.loc "E204"
                   (sp "CashSweep percentage %s is outside (0%%, 100%%]" (pct p)))
      | LockupDistributions | EventOfDefault -> ())
    f.covenants;
  let find_metric m =
    List.find_opt (fun (lt : covenant located) -> lt.v.metric = m) f.covenants
  in
  match (find_metric MaxSeniorLeverage, find_metric MaxTotalLeverage) with
  | Some s, Some t ->
      if s.v.threshold > t.v.threshold then
        add (err s.loc "E203"
               (sp "MaxSeniorLeverage %s cannot exceed MaxTotalLeverage %s"
                  (mult s.v.threshold) (mult t.v.threshold)))
  | _ -> ()

let check_continuation add (f : fund) =
  match f.continuation with
  | None -> ()
  | Some [] ->
      add (err f.fund_loc "E300"
             "continuation block must declare at least one election")
  | Some terms ->
      let roll = ref false and cash = ref false in
      List.iter
        (fun (lt : continuation_term located) ->
          match lt.v with
          | RollOverOption ->
              if !roll then add (err lt.loc "E301" "duplicate RollOverOption")
              else roll := true
          | CashOutDiscount p ->
              if !cash then add (err lt.loc "E302" "duplicate CashOutDiscount")
              else cash := true;
              if p <= 0 || p > pc 150 then
                add (err lt.loc "E303"
                       (sp "cash-out price %s of NAV is outside (0%%, 150%%]" (pct p)))
              else if p > pc 100 then
                add (warn lt.loc "W300"
                       (sp "cash-out price %s of NAV is a premium to NAV" (pct p)))
              else if p < pc 80 then
                add (warn lt.loc "W301"
                       (sp "cash-out price %s of NAV is a deep discount; expect LP scrutiny"
                          (pct p))))
        terms;
      if not !roll then
        add (warn f.fund_loc "W302"
               "no RollOverOption declared; LPs cannot elect to roll into the continuation vehicle");
      if not !cash then
        add (warn f.fund_loc "W303"
               "no CashOutDiscount declared; LPs have no liquidity election")

let check (f : fund) : (validated, diagnostic list) result =
  let acc = ref [] in
  let add d = acc := d :: !acc in
  check_waterfall add f;
  check_covenants add f;
  check_continuation add f;
  let diags =
    List.stable_sort
      (fun a b -> compare (a.at.line, a.at.col) (b.at.line, b.at.col))
      (List.rev !acc)
  in
  if List.exists (fun d -> d.severity = Sev_error) diags then Error diags
  else Ok { fund = f; warnings = diags }
