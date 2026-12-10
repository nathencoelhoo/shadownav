(* compile.ml - source text -> AST -> validated AST -> JSON plan. *)
open Ast

let diag at code message = { severity = Sev_error; at; code; message }

let parse_string (src : string) : (fund, diagnostic list) result =
  let lexbuf = Lexing.from_string src in
  try Ok (Parser.program Lexer.token lexbuf) with
  | Lexer.Lexer_error (at, msg) ->
      Error [ diag at "E001" ("lexical error: " ^ msg) ]
  | Parser.Error ->
      let p = Lexing.lexeme_start_p lexbuf in
      let at =
        { line = p.Lexing.pos_lnum;
          col = p.Lexing.pos_cnum - p.Lexing.pos_bol + 1 }
      in
      let tok = Lexing.lexeme lexbuf in
      let msg =
        if tok = "" then "syntax error: unexpected end of input"
        else Printf.sprintf "syntax error near '%s'" tok
      in
      Error [ diag at "E002" msg ]

let check_string (src : string) : (Typechecker.validated, diagnostic list) result =
  match parse_string src with
  | Error ds -> Error ds
  | Ok f -> Typechecker.check f

let compile_string (src : string) : (string, diagnostic list) result =
  match check_string src with
  | Error ds -> Error ds
  | Ok v -> Ok (Export.to_json_string v)
