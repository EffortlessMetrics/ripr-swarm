# Fixture: early_err_aliased_exit_same

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20552

## Given

The diff adds `if s.starts_with('-') { return Err(E::Minus); }` to `parse`.
Below it, an input shorter than three bytes returns `Err(E::DEF)`, where
`E::DEF` is an associated constant with the value `E::Minus`. The test compares
`parse("-1")` with `Err(E::Minus)`, which holds with and without the guard.

## When

`cargo xtask fixtures early_err_aliased_exit_same` runs the public diff producer.

## Then

The added `return Err(E::Minus);` reads `weakly_exposed`. RIPR-SPEC-0108
independently pins the class.

## Must Not

Read `E::DEF` as another variant of `E`, so that the test is credited with noticing the guard.
