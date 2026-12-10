{
(* lexer.mll - tokenizer. Numeric literals are converted to exact scaled
   integers here; the text never passes through a float. *)
open Parser

exception Lexer_error of Ast.loc * string

let loc_of (lexbuf : Lexing.lexbuf) : Ast.loc =
  let p = Lexing.lexeme_start_p lexbuf in
  { Ast.line = p.Lexing.pos_lnum;
    col = p.Lexing.pos_cnum - p.Lexing.pos_bol + 1 }

let fail lexbuf msg = raise (Lexer_error (loc_of lexbuf, msg))

let keywords : (string, Parser.token) Hashtbl.t = Hashtbl.create 64

let () =
  List.iter
    (fun (k, v) -> Hashtbl.replace keywords k v)
    [ ("fund", FUND);
      ("structure", STRUCTURE);
      ("European", EUROPEAN);
      ("American", AMERICAN);
      ("waterfall", WATERFALL);
      ("covenants", COVENANTS);
      ("continuation", CONTINUATION);
      ("ReturnOfCapital", RETURN_OF_CAPITAL);
      ("PreferredReturn", PREFERRED_RETURN);
      ("GPCatchUp", GP_CATCH_UP);
      ("CarriedInterestSplit", CARRIED_INTEREST_SPLIT);
      ("ClawbackEscrow", CLAWBACK_ESCROW);
      ("Compounded", COMPOUNDED);
      ("Simple", SIMPLE);
      ("MaxTotalLeverage", MAX_TOTAL_LEVERAGE);
      ("MaxSeniorLeverage", MAX_SENIOR_LEVERAGE);
      ("MinInterestCoverage", MIN_INTEREST_COVERAGE);
      ("MinFixedChargeCoverage", MIN_FIXED_CHARGE_COVERAGE);
      ("LockupDistributions", LOCKUP_DISTRIBUTIONS);
      ("CashSweep", CASH_SWEEP);
      ("EventOfDefault", EVENT_OF_DEFAULT);
      ("RollOverOption", ROLL_OVER_OPTION);
      ("CashOutDiscount", CASH_OUT_DISCOUNT);
      ("NAV", NAV) ]

let ratio lexbuf conv text =
  match Ast.Fixed.parse_decimal text with
  | Stdlib.Error m -> fail lexbuf m
  | Stdlib.Ok dec ->
      (match conv dec with
       | Stdlib.Ok r -> r
       | Stdlib.Error m -> fail lexbuf m)
}

let digit = ['0'-'9']
let number = digit+ ('.' digit+)?
let ident_start = ['A'-'Z' 'a'-'z' '_']
let ident_char = ident_start | digit

rule token = parse
  | [' ' '\t' '\r']+     { token lexbuf }
  | '\n'                 { Lexing.new_line lexbuf; token lexbuf }
  | "//" [^ '\n']*       { token lexbuf }
  | "/*"                 { let start = loc_of lexbuf in
                           comment start lexbuf;
                           token lexbuf }
  | (number as s) '%'    { PCT (ratio lexbuf Ast.Fixed.of_percent_decimal s) }
  | (number as s) 'x'    { MULT (ratio lexbuf Ast.Fixed.of_multiple_decimal s) }
  | (number as s)        { NUM (ratio lexbuf Ast.Fixed.of_percent_decimal s) }
  | '"' ([^ '"' '\n']* as s) '"' { STRING s }
  | "->"                 { ARROW }
  | '/'                  { SLASH }
  | '{'                  { LBRACE }
  | '}'                  { RBRACE }
  | '('                  { LPAREN }
  | ')'                  { RPAREN }
  | ';'                  { SEMI }
  | ','                  { COMMA }
  | (ident_start ident_char*) as id
      { match Hashtbl.find_opt keywords id with
        | Some t -> t
        | None -> fail lexbuf (Printf.sprintf "unknown identifier '%s'" id) }
  | eof                  { EOF }
  | _ as c               { fail lexbuf (Printf.sprintf "unexpected character '%c'" c) }

and comment start = parse
  | "*/"                 { () }
  | '\n'                 { Lexing.new_line lexbuf; comment start lexbuf }
  | eof                  { raise (Lexer_error (start, "unterminated comment")) }
  | _                    { comment start lexbuf }
