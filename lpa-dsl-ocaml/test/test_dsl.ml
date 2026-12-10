(* test_dsl.ml - dependency-free test harness for the LPA/covenant DSL. *)
open Shadownav_dsl
open Ast

let failures = ref 0
let total = ref 0

let check name cond =
  incr total;
  if cond then Printf.printf "  ok   %s\n" name
  else begin
    incr failures;
    Printf.printf "  FAIL %s\n" name
  end

let contains hay needle =
  let hl = String.length hay and nl = String.length needle in
  let rec go i = i + nl <= hl && (String.sub hay i nl = needle || go (i + 1)) in
  go 0

let good_src =
  {|
fund "ShadowNAV Fund I" {
  structure European;
  waterfall {
    ReturnOfCapital;
    PreferredReturn(8.0%);
    GPCatchUp(100% -> 20%);
    CarriedInterestSplit(80/20);
    ClawbackEscrow(15%);
  }
  covenants {
    MaxTotalLeverage(5.5x) -> LockupDistributions;
  }
  continuation {
    RollOverOption;
    CashOutDiscount(93.5% NAV);
  }
}
|}

let american_src =
  {|
fund "ShadowNAV Fund II" {
  structure American;
  waterfall {
    ReturnOfCapital;
    PreferredReturn(7.5%, Simple);
    GPCatchUp(50% -> 20%);
    CarriedInterestSplit(80/20);
    ClawbackEscrow(20%);
  }
  covenants {
    MaxTotalLeverage(6.0x) -> LockupDistributions;
    MaxSeniorLeverage(4.0x) -> CashSweep(50%);
    MinInterestCoverage(2.0x) -> LockupDistributions;
    MinFixedChargeCoverage(1.1x) -> EventOfDefault;
  }
  continuation {
    RollOverOption;
    CashOutDiscount(92.0% NAV);
  }
}
|}

let std_wf =
  "ReturnOfCapital; PreferredReturn(8.0%); GPCatchUp(100% -> 20%); \
   CarriedInterestSplit(80/20); ClawbackEscrow(15%);"

let mk ?(name = "T") ?(structure = "European") ?(covenants = "")
    ?(continuation = "") waterfall =
  Printf.sprintf
    "fund \"%s\" {\n  structure %s;\n  waterfall {\n%s\n  }\n%s\n%s\n}\n" name
    structure waterfall covenants continuation

let codes src =
  match Compile.check_string src with
  | Ok _ -> []
  | Error ds -> List.map (fun d -> d.code) ds

let warning_codes src =
  match Compile.check_string src with
  | Ok v -> List.map (fun d -> d.code) v.Typechecker.warnings
  | Error _ -> []

let has_error code src = List.mem code (codes src)
let is_ok src = match Compile.check_string src with Ok _ -> true | Error _ -> false

let () =
  print_endline "== fixed-point literals ==";
  check "parse_decimal 8.0" (Fixed.parse_decimal "8.0" = Ok (80, 1));
  check "8.0% -> 80_000" (Fixed.of_percent_decimal (80, 1) = Ok 80_000);
  check "93.5% -> 935_000" (Fixed.of_percent_decimal (935, 1) = Ok 935_000);
  check "100% -> 1_000_000" (Fixed.of_percent_decimal (100, 0) = Ok 1_000_000);
  check "5.5x -> 5_500_000" (Fixed.of_multiple_decimal (55, 1) = Ok 5_500_000);
  check "5 decimal percent rejected"
    (match Fixed.of_percent_decimal (800001, 5) with Error _ -> true | Ok _ -> false);
  check "13 digit literal rejected"
    (match Fixed.parse_decimal "1234567890123" with Error _ -> true | Ok _ -> false);
  check "render 93.5%" (Fixed.to_percent_string 935_000 = "93.5%");
  check "render 8.0%" (Fixed.to_percent_string 80_000 = "8.0%");
  check "render 5.5x" (Fixed.to_multiple_string 5_500_000 = "5.5x");

  print_endline "== parsing ==";
  (match Compile.parse_string good_src with
   | Error _ -> check "parse good_src" false
   | Ok f ->
       check "fund name" (f.name = "ShadowNAV Fund I");
       check "structure European" (f.structure = European);
       check "five tiers with exact values"
         (match List.map (fun (lt : tier located) -> lt.v) f.tiers with
          | [ ReturnOfCapital;
              PreferredReturn { rate = 80_000; compounding = Compounded };
              GPCatchUp { gp_share = 1_000_000; target_carry = 200_000 };
              CarriedInterestSplit { lp = 800_000; gp = 200_000 };
              ClawbackEscrow { holdback = 150_000 } ] -> true
          | _ -> false);
       check "covenant parsed"
         (match f.covenants with
          | [ { v = { metric = MaxTotalLeverage; threshold = 5_500_000;
                      action = LockupDistributions }; _ } ] -> true
          | _ -> false);
       check "continuation parsed"
         (match f.continuation with
          | Some [ { v = RollOverOption; _ }; { v = CashOutDiscount 935_000; _ } ] -> true
          | _ -> false));
  check "American fund parses and checks" (is_ok american_src);
  check "Simple compounding parsed"
    (match Compile.parse_string american_src with
     | Ok { tiers = [ _; { v = PreferredReturn { compounding = Simple; _ }; _ }; _; _; _ ]; _ } -> true
     | _ -> false);
  check "comments accepted"
    (is_ok
       "// header\nfund \"C\" { /* block\n comment */ structure European; waterfall { ReturnOfCapital; CarriedInterestSplit(80/20); } }\n");

  print_endline "== lexical and syntax errors ==";
  check "5-decimal percent -> E001"
    (has_error "E001" (mk "ReturnOfCapital; PreferredReturn(8.00001%); CarriedInterestSplit(80/20);"));
  check "7-decimal multiple -> E001"
    (has_error "E001"
       (mk ~covenants:"covenants { MaxTotalLeverage(5.1234567x) -> LockupDistributions; }" std_wf));
  check "unknown identifier -> E001" (has_error "E001" (mk "Foo;"));
  check "unterminated comment -> E001" (has_error "E001" "fund /* oops");
  check "missing semicolon -> E002, correct line"
    (match Compile.parse_string "fund \"T\" {\n  structure European\n  waterfall { ReturnOfCapital; } }" with
     | Error [ d ] -> d.code = "E002" && d.at.line = 3
     | _ -> false);

  print_endline "== type-checker: waterfall ==";
  check "good_src has zero diagnostics"
    (match Compile.check_string good_src with
     | Ok v -> v.Typechecker.warnings = []
     | Error _ -> false);
  check "missing ReturnOfCapital -> E101"
    (has_error "E101" (mk "PreferredReturn(8.0%); CarriedInterestSplit(80/20);"));
  check "duplicate tier -> E102"
    (has_error "E102" (mk "ReturnOfCapital; ReturnOfCapital; CarriedInterestSplit(80/20);"));
  check "out-of-order tier -> E103"
    (has_error "E103" (mk "PreferredReturn(8.0%); ReturnOfCapital; CarriedInterestSplit(80/20);"));
  check "missing split -> E104" (has_error "E104" (mk "ReturnOfCapital; PreferredReturn(8.0%);"));
  check "empty waterfall -> E100" (has_error "E100" (mk ""));
  check "pref 60% -> E111"
    (has_error "E111" (mk "ReturnOfCapital; PreferredReturn(60.0%); CarriedInterestSplit(80/20);"));
  check "pref 20% -> W111 only"
    (List.mem "W111"
       (warning_codes
          (mk "ReturnOfCapital; PreferredReturn(20.0%); GPCatchUp(100% -> 20%); CarriedInterestSplit(80/20); ClawbackEscrow(15%);")));
  check "catch-up without pref -> E121"
    (has_error "E121" (mk "ReturnOfCapital; GPCatchUp(100% -> 20%); CarriedInterestSplit(80/20);"));
  check "catch-up share < target -> E125"
    (has_error "E125"
       (mk "ReturnOfCapital; PreferredReturn(8.0%); GPCatchUp(10% -> 20%); CarriedInterestSplit(80/20); ClawbackEscrow(15%);"));
  check "catch-up target <> split GP -> E126"
    (has_error "E126"
       (mk "ReturnOfCapital; PreferredReturn(8.0%); GPCatchUp(100% -> 25%); CarriedInterestSplit(80/20); ClawbackEscrow(15%);"));
  check "split sums to 110 -> E132"
    (has_error "E132" (mk "ReturnOfCapital; CarriedInterestSplit(80/30);"));
  check "zero GP share -> E133"
    (has_error "E133" (mk "ReturnOfCapital; CarriedInterestSplit(100/0);"));
  check "clawback 0% -> E141"
    (has_error "E141" (mk "ReturnOfCapital; CarriedInterestSplit(80/20); ClawbackEscrow(0%);"));
  check "American without clawback -> E150"
    (has_error "E150" (mk ~structure:"American" "ReturnOfCapital; CarriedInterestSplit(80/20);"));
  check "European without clawback -> W150 warning only"
    (List.mem "W150" (warning_codes (mk "ReturnOfCapital; CarriedInterestSplit(80/20);")));
  check "pref without catch-up -> W121"
    (List.mem "W121"
       (warning_codes (mk "ReturnOfCapital; PreferredReturn(8.0%); CarriedInterestSplit(80/20); ClawbackEscrow(15%);")));

  print_endline "== type-checker: covenants ==";
  let cov body = mk ~covenants:("covenants { " ^ body ^ " }") std_wf in
  check "duplicate covenant -> E200"
    (has_error "E200"
       (cov "MaxTotalLeverage(5.5x) -> LockupDistributions; MaxTotalLeverage(6.0x) -> EventOfDefault;"));
  check "leverage 25x -> E201"
    (has_error "E201" (cov "MaxTotalLeverage(25.0x) -> LockupDistributions;"));
  check "coverage 0.5x -> E202"
    (has_error "E202" (cov "MinInterestCoverage(0.5x) -> LockupDistributions;"));
  check "senior > total -> E203"
    (has_error "E203"
       (cov "MaxSeniorLeverage(6.0x) -> LockupDistributions; MaxTotalLeverage(5.0x) -> LockupDistributions;"));
  check "CashSweep(0%) -> E204"
    (has_error "E204" (cov "MaxTotalLeverage(5.5x) -> CashSweep(0%);"));
  check "all four covenants + all actions accepted" (is_ok american_src);

  print_endline "== type-checker: continuation ==";
  let cont body = mk ~continuation:("continuation { " ^ body ^ " }") std_wf in
  check "empty continuation -> E300" (has_error "E300" (cont ""));
  check "duplicate roll -> E301" (has_error "E301" (cont "RollOverOption; RollOverOption;"));
  check "duplicate cash-out -> E302"
    (has_error "E302" (cont "CashOutDiscount(90% NAV); CashOutDiscount(91% NAV);"));
  check "cash-out 200% -> E303" (has_error "E303" (cont "CashOutDiscount(200% NAV);"));
  check "premium 105% -> W300"
    (List.mem "W300" (warning_codes (cont "RollOverOption; CashOutDiscount(105% NAV);")));
  check "deep discount 70% -> W301"
    (List.mem "W301" (warning_codes (cont "RollOverOption; CashOutDiscount(70% NAV);")));
  check "cash-out only -> W302"
    (List.mem "W302" (warning_codes (cont "CashOutDiscount(93.5% NAV);")));
  check "roll only -> W303" (List.mem "W303" (warning_codes (cont "RollOverOption;")));

  print_endline "== JSON export ==";
  (match Compile.compile_string good_src with
   | Error _ -> check "compile good_src" false
   | Ok json ->
       check "schema tag" (contains json "\"schema\": \"shadownav.execution-plan/1\"");
       check "scale" (contains json "\"scale\": 1000000");
       check "pref rate integer" (contains json "\"rate\": 80000");
       check "catch-up share" (contains json "\"gp_share\": 1000000");
       check "catch-up target" (contains json "\"target_carry\": 200000");
       check "split lp" (contains json "\"lp\": 800000");
       check "split gp" (contains json "\"gp\": 200000");
       check "clawback" (contains json "\"holdback\": 150000");
       check "covenant threshold" (contains json "\"threshold\": 5500000");
       check "covenant action" (contains json "\"type\": \"LockupDistributions\"");
       check "roll flag" (contains json "\"roll_over_option\": true");
       check "cash-out price" (contains json "\"cash_out_price_nav\": 935000");
       check "no float exponents" (not (contains json "e+") && not (contains json "E+"));
       check "deterministic output" (Compile.compile_string good_src = Ok json));
  check "absent continuation exports null"
    (match Compile.compile_string (mk std_wf) with
     | Ok json -> contains json "\"continuation\": null"
     | Error _ -> false);
  check "backslash in name is escaped"
    (match Compile.compile_string (mk ~name:"a\\b" std_wf) with
     | Ok json -> contains json "\"name\": \"a\\\\b\""
     | Error _ -> false);
  check "invalid source yields no JSON"
    (match Compile.compile_string (mk "ReturnOfCapital;") with Error _ -> true | Ok _ -> false);

  Printf.printf "\n%d checks, %d failed\n" !total !failures;
  if !failures > 0 then exit 1
