# Fixture: python_builtin_name_operand_not_changed_sink

Spec: RIPR-SPEC-0028

## Given

`Regex.__init__` changes one operator inside a conditional expression:
`"flags=" + str(flags) if flags else ""` becomes `"flags=" - str(flags) if flags else ""`.
The only test builds `Regex(str("foo"))` and asserts `validate`. It never passes
`flags=` and never reads `_label` or `repr(...)`, so it cannot notice the edit.

## When

`cargo xtask fixtures python_builtin_name_operand_not_changed_sink`

## Then

The finding is not `exposed`. The operator edit leaves an empty token delta.
The conditional expression takes the control-flow fallback, which offers the
line's tokens as the changed sink. `str` is a builtin (the annotation and the
`str(flags)` call), and the test spells it only in `str("foo")`. That is token
coincidence on a builtin name, not observation of the changed branch (#19068).

## Must Not

Credit `changed_sink_token` from the builtin `str`. The RIPR-SPEC-0108
honesty corpus independently caps the finding at `weakly_exposed`.
