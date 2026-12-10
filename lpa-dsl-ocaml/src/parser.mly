%{
(* parser.mly - LR(1) grammar for the ShadowNAV LPA / covenant DSL. *)
open Ast

let loc_of (p : Lexing.position) : loc =
  { line = p.Lexing.pos_lnum; col = p.Lexing.pos_cnum - p.Lexing.pos_bol + 1 }
%}

%token FUND STRUCTURE EUROPEAN AMERICAN WATERFALL COVENANTS CONTINUATION
%token RETURN_OF_CAPITAL PREFERRED_RETURN GP_CATCH_UP
%token CARRIED_INTEREST_SPLIT CLAWBACK_ESCROW COMPOUNDED SIMPLE
%token MAX_TOTAL_LEVERAGE MAX_SENIOR_LEVERAGE
%token MIN_INTEREST_COVERAGE MIN_FIXED_CHARGE_COVERAGE
%token LOCKUP_DISTRIBUTIONS CASH_SWEEP EVENT_OF_DEFAULT
%token ROLL_OVER_OPTION CASH_OUT_DISCOUNT NAV
%token LBRACE RBRACE LPAREN RPAREN SEMI COMMA ARROW SLASH
%token <string> STRING
%token <int> PCT MULT NUM
%token EOF

%start <Ast.fund> program

%%

program:
  | FUND; name = STRING; LBRACE;
    s = structure_decl;
    w = waterfall_block;
    c = option(covenants_block);
    k = option(continuation_block);
    RBRACE; EOF
    { { name;
        fund_loc = loc_of $startpos;
        structure = s;
        tiers = w;
        covenants = (match c with Some l -> l | None -> []);
        continuation = k } }

structure_decl:
  | STRUCTURE; s = structure_kind; SEMI { s }

structure_kind:
  | EUROPEAN { European }
  | AMERICAN { American }

waterfall_block:
  | WATERFALL; LBRACE; ts = list(tier_stmt); RBRACE { ts }

tier_stmt:
  | t = tier; SEMI { { v = t; loc = loc_of $startpos } }

tier:
  | RETURN_OF_CAPITAL
      { ReturnOfCapital }
  | PREFERRED_RETURN; LPAREN; r = PCT; c = compounding_opt; RPAREN
      { PreferredReturn { rate = r; compounding = c } }
  | GP_CATCH_UP; LPAREN; a = PCT; ARROW; b = PCT; RPAREN
      { GPCatchUp { gp_share = a; target_carry = b } }
  | CARRIED_INTEREST_SPLIT; LPAREN; l = NUM; SLASH; g = NUM; RPAREN
      { CarriedInterestSplit { lp = l; gp = g } }
  | CLAWBACK_ESCROW; LPAREN; h = PCT; RPAREN
      { ClawbackEscrow { holdback = h } }

compounding_opt:
  | { Compounded }
  | COMMA; COMPOUNDED { Compounded }
  | COMMA; SIMPLE { Simple }

covenants_block:
  | COVENANTS; LBRACE; cs = list(covenant_stmt); RBRACE { cs }

covenant_stmt:
  | m = metric; LPAREN; t = MULT; RPAREN; ARROW; a = action; SEMI
      { { v = { metric = m; threshold = t; action = a };
          loc = loc_of $startpos } }

metric:
  | MAX_TOTAL_LEVERAGE { MaxTotalLeverage }
  | MAX_SENIOR_LEVERAGE { MaxSeniorLeverage }
  | MIN_INTEREST_COVERAGE { MinInterestCoverage }
  | MIN_FIXED_CHARGE_COVERAGE { MinFixedChargeCoverage }

action:
  | LOCKUP_DISTRIBUTIONS { LockupDistributions }
  | CASH_SWEEP; LPAREN; p = PCT; RPAREN { CashSweep p }
  | EVENT_OF_DEFAULT { EventOfDefault }

continuation_block:
  | CONTINUATION; LBRACE; ts = list(continuation_stmt); RBRACE { ts }

continuation_stmt:
  | t = continuation_term; SEMI { { v = t; loc = loc_of $startpos } }

continuation_term:
  | ROLL_OVER_OPTION { RollOverOption }
  | CASH_OUT_DISCOUNT; LPAREN; p = PCT; NAV; RPAREN { CashOutDiscount p }
