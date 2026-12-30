# Fixture: early_err_aliased_exit_other

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20552

## Given

The diff adds `if s.starts_with('-') { return Err(E::Minus); }` to `parse`.
Below it, an input shorter than three bytes returns `Err(E::DEF)`, where
`E::DEF` is an associated constant with the value `E::Short`. The test compares
`parse("-1")` with `Err(E::Minus)`, which fails without the guard.

## When

`cargo xtask fixtures early_err_aliased_exit_other` runs the public diff producer.

## Then

The added `return Err(E::Minus);` reads `exposed`. RIPR-SPEC-0108
independently pins the class.

## Must Not

Withhold the credit because the other return goes through a constant: its value is another variant.
