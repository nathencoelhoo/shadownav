(* ast.ml - Abstract syntax of the ShadowNAV LPA / covenant DSL.

   Numeric policy
   --------------
   The DSL carries no monetary amounts: only dimensionless rates and
   multiples. Every numeric literal is parsed from its decimal text
   directly into an exact integer scaled by 10^6 (no float is ever
   created, not even transiently):

     8.0%   -> 80_000      (ratio 0.08)
     93.5%  -> 935_000
     5.5x   -> 5_500_000
     100%   -> 1_000_000

   Literals are limited to 12 significant digits, so every value, and
   every sum the type-checker performs, fits a native OCaml int with
   enormous headroom. The Rust engine widens these to i128 on load. *)

type loc = { line : int; col : int }

let dummy_loc = { line = 0; col = 0 }

module Fixed = struct
  type t = int

  let scale = 1_000_000

  let rec pow10 n = if n <= 0 then 1 else 10 * pow10 (n - 1)

  (* "12.345" -> Ok (12345, 3): integer mantissa and count of fraction digits. *)
  let parse_decimal (s : string) : (int * int, string) result =
    let ip, fp =
      match String.index_opt s '.' with
      | None -> (s, "")
      | Some i ->
          (String.sub s 0 i, String.sub s (i + 1) (String.length s - i - 1))
    in
    let digits = ip ^ fp in
    if digits = "" then Error "empty numeric literal"
    else if String.length digits > 12 then
      Error "numeric literal exceeds 12 significant digits"
    else Ok (int_of_string digits, String.length fp)

  (* A percentage literal (8.0%) becomes a ratio scaled by 10^6.
     Exactness requires at most 4 decimal places. *)
  let of_percent_decimal ((m, d) : int * int) : (t, string) result =
    if d > 4 then Error "percentages support at most 4 decimal places"
    else Ok (m * pow10 (4 - d))

  (* A multiple literal (5.5x) becomes a ratio scaled by 10^6. *)
  let of_multiple_decimal ((m, d) : int * int) : (t, string) result =
    if d > 6 then Error "multiples support at most 6 decimal places"
    else Ok (m * pow10 (6 - d))

  let of_percent_int (p : int) : t = p * 10_000
  let of_multiple_int (n : int) : t = n * scale

  let trim_zeros (frac : string) : string =
    let n = ref (String.length frac) in
    while !n > 1 && frac.[!n - 1] = '0' do
      decr n
    done;
    String.sub frac 0 !n

  let to_percent_string (t : t) : string =
    Printf.sprintf "%d.%s%%" (t / 10_000)
      (trim_zeros (Printf.sprintf "%04d" (t mod 10_000)))

  let to_multiple_string (t : t) : string =
    Printf.sprintf "%d.%sx" (t / scale)
      (trim_zeros (Printf.sprintf "%06d" (t mod scale)))
end

type 'a located = { v : 'a; loc : loc }

type structure = European | American
type compounding = Compounded | Simple

type tier =
  | ReturnOfCapital
  | PreferredReturn of { rate : Fixed.t; compounding : compounding }
  | GPCatchUp of { gp_share : Fixed.t; target_carry : Fixed.t }
  | CarriedInterestSplit of { lp : Fixed.t; gp : Fixed.t }
  | ClawbackEscrow of { holdback : Fixed.t }

type covenant_metric =
  | MaxTotalLeverage
  | MaxSeniorLeverage
  | MinInterestCoverage
  | MinFixedChargeCoverage

type covenant_action =
  | LockupDistributions
  | CashSweep of Fixed.t
  | EventOfDefault

type covenant = {
  metric : covenant_metric;
  threshold : Fixed.t;
  action : covenant_action;
}

type continuation_term =
  | RollOverOption
  | CashOutDiscount of Fixed.t  (* price as a fraction of reference NAV *)

type fund = {
  name : string;
  fund_loc : loc;
  structure : structure;
  tiers : tier located list;
  covenants : covenant located list;
  continuation : continuation_term located list option;
      (* None = block absent; Some [] = block present but empty *)
}

type severity = Sev_error | Sev_warning

type diagnostic = {
  severity : severity;
  at : loc;
  code : string;
  message : string;
}

let structure_name = function European -> "European" | American -> "American"
let compounding_name = function Compounded -> "Compounded" | Simple -> "Simple"

let tier_name = function
  | ReturnOfCapital -> "ReturnOfCapital"
  | PreferredReturn _ -> "PreferredReturn"
  | GPCatchUp _ -> "GPCatchUp"
  | CarriedInterestSplit _ -> "CarriedInterestSplit"
  | ClawbackEscrow _ -> "ClawbackEscrow"

let metric_name = function
  | MaxTotalLeverage -> "MaxTotalLeverage"
  | MaxSeniorLeverage -> "MaxSeniorLeverage"
  | MinInterestCoverage -> "MinInterestCoverage"
  | MinFixedChargeCoverage -> "MinFixedChargeCoverage"

let string_of_diagnostic ?(file = "<input>") (d : diagnostic) : string =
  Printf.sprintf "%s:%d:%d: %s[%s]: %s" file d.at.line d.at.col
    (match d.severity with Sev_error -> "error" | Sev_warning -> "warning")
    d.code d.message
