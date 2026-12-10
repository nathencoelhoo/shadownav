(* export.ml - deterministic JSON execution plan for the Rust engine.
   Hand-rolled printer: no dependencies, fixed key order, two-space indent,
   integers only (every rate is a 10^6-scaled integer; see "scale"). *)
open Ast

type json =
  | Null
  | Bool of bool
  | Int of int
  | Str of string
  | Arr of json list
  | Obj of (string * json) list

let quote (s : string) : string =
  let b = Buffer.create (String.length s + 2) in
  Buffer.add_char b '"';
  String.iter
    (fun c ->
      match c with
      | '"' -> Buffer.add_string b "\\\""
      | '\\' -> Buffer.add_string b "\\\\"
      | '\n' -> Buffer.add_string b "\\n"
      | '\r' -> Buffer.add_string b "\\r"
      | '\t' -> Buffer.add_string b "\\t"
      | c when Char.code c < 0x20 ->
          Buffer.add_string b (Printf.sprintf "\\u%04x" (Char.code c))
      | c -> Buffer.add_char b c)
    s;
  Buffer.add_char b '"';
  Buffer.contents b

let rec write buf lvl j =
  let indent n = Buffer.add_string buf (String.make (2 * n) ' ') in
  match j with
  | Null -> Buffer.add_string buf "null"
  | Bool b -> Buffer.add_string buf (if b then "true" else "false")
  | Int n -> Buffer.add_string buf (string_of_int n)
  | Str s -> Buffer.add_string buf (quote s)
  | Arr [] -> Buffer.add_string buf "[]"
  | Arr items ->
      Buffer.add_string buf "[\n";
      List.iteri
        (fun i item ->
          if i > 0 then Buffer.add_string buf ",\n";
          indent (lvl + 1);
          write buf (lvl + 1) item)
        items;
      Buffer.add_char buf '\n';
      indent lvl;
      Buffer.add_char buf ']'
  | Obj [] -> Buffer.add_string buf "{}"
  | Obj fields ->
      Buffer.add_string buf "{\n";
      List.iteri
        (fun i (k, v) ->
          if i > 0 then Buffer.add_string buf ",\n";
          indent (lvl + 1);
          Buffer.add_string buf (quote k);
          Buffer.add_string buf ": ";
          write buf (lvl + 1) v)
        fields;
      Buffer.add_char buf '\n';
      indent lvl;
      Buffer.add_char buf '}'

let tier_json (seq : int) (lt : tier located) : json =
  let op name rest = Obj (("seq", Int seq) :: ("op", Str name) :: rest) in
  match lt.v with
  | ReturnOfCapital -> op "ReturnOfCapital" []
  | PreferredReturn { rate; compounding } ->
      op "PreferredReturn"
        [ ("rate", Int rate); ("compounding", Str (compounding_name compounding)) ]
  | GPCatchUp { gp_share; target_carry } ->
      op "GPCatchUp" [ ("gp_share", Int gp_share); ("target_carry", Int target_carry) ]
  | CarriedInterestSplit { lp; gp } ->
      op "CarriedInterestSplit" [ ("lp", Int lp); ("gp", Int gp) ]
  | ClawbackEscrow { holdback } -> op "ClawbackEscrow" [ ("holdback", Int holdback) ]

let action_json = function
  | LockupDistributions -> Obj [ ("type", Str "LockupDistributions") ]
  | CashSweep p -> Obj [ ("type", Str "CashSweep"); ("sweep_pct", Int p) ]
  | EventOfDefault -> Obj [ ("type", Str "EventOfDefault") ]

let covenant_json (seq : int) (lt : covenant located) : json =
  let c = lt.v in
  Obj
    [ ("seq", Int seq);
      ("metric", Str (metric_name c.metric));
      ("threshold", Int c.threshold);
      ("action", action_json c.action) ]

let continuation_json = function
  | None -> Null
  | Some terms ->
      let roll = List.exists (fun (lt : continuation_term located) -> lt.v = RollOverOption) terms in
      let cash =
        List.find_map
          (fun (lt : continuation_term located) ->
            match lt.v with CashOutDiscount p -> Some p | RollOverOption -> None)
          terms
      in
      Obj
        [ ("roll_over_option", Bool roll);
          ("cash_out_price_nav", (match cash with Some p -> Int p | None -> Null)) ]

let diag_json (d : diagnostic) : json =
  Obj
    [ ("code", Str d.code);
      ("line", Int d.at.line);
      ("col", Int d.at.col);
      ("message", Str d.message) ]

let to_json_string (v : Typechecker.validated) : string =
  let f = v.Typechecker.fund in
  let plan =
    Obj
      [ ("schema", Str "shadownav.execution-plan/1");
        ("scale", Int Fixed.scale);
        ( "fund",
          Obj
            [ ("name", Str f.name);
              ("structure", Str (structure_name f.structure));
              ("waterfall", Arr (List.mapi tier_json f.tiers));
              ("covenants", Arr (List.mapi covenant_json f.covenants));
              ("continuation", continuation_json f.continuation) ] );
        ("warnings", Arr (List.map diag_json v.Typechecker.warnings)) ]
  in
  let buf = Buffer.create 1024 in
  write buf 0 plan;
  Buffer.contents buf
