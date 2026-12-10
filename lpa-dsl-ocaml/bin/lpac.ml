(* lpac - ShadowNAV LPA/covenant DSL compiler CLI.
     lpac check   <file.lpa>
     lpac compile <file.lpa> [-o <plan.json>] *)
open Shadownav_dsl

let usage = "usage: lpac (check <file.lpa> | compile <file.lpa> [-o <plan.json>])"

let read_source path =
  try
    let ic = open_in_bin path in
    let n = in_channel_length ic in
    let s = really_input_string ic n in
    close_in ic;
    s
  with Sys_error msg ->
    prerr_endline msg;
    exit 1

let print_diags file diags =
  List.iter (fun d -> prerr_endline (Ast.string_of_diagnostic ~file d)) diags

let run_check file =
  match Compile.check_string (read_source file) with
  | Error ds ->
      print_diags file ds;
      exit 1
  | Ok v ->
      print_diags file v.Typechecker.warnings;
      print_endline ("OK: " ^ file)

let run_compile file out =
  match Compile.check_string (read_source file) with
  | Error ds ->
      print_diags file ds;
      exit 1
  | Ok v -> (
      print_diags file v.Typechecker.warnings;
      let json = Export.to_json_string v in
      match out with
      | None -> print_endline json
      | Some path ->
          let oc = open_out_bin path in
          output_string oc json;
          output_char oc '\n';
          close_out oc)

let () =
  match List.tl (Array.to_list Sys.argv) with
  | [ "check"; file ] -> run_check file
  | [ "compile"; file ] -> run_compile file None
  | [ "compile"; file; "-o"; out ] -> run_compile file (Some out)
  | _ ->
      prerr_endline usage;
      exit 2
