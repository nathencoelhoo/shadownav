(** Semantic validation of a parsed fund. A [validated] value can only be
    produced by [check], so the JSON exporter cannot be handed an
    unchecked AST. *)

type validated = private {
  fund : Ast.fund;
  warnings : Ast.diagnostic list;
}

val check : Ast.fund -> (validated, Ast.diagnostic list) result
(** [Error ds] contains every error and warning, sorted by source position.
    [Ok v] carries only warnings. *)
