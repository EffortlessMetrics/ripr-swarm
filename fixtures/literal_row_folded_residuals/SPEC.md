# Fixture: literal_row_folded_residuals

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. Each test runs the rows
`[(10, 0), (9, 0)]` through an asserted value that folds the owner's result to
a constant: a crate-qualified call, a folded `let` name inside a sum, a method
call and a tuple, a folded value two `let`s away, a negated float zero, a
remainder by `-1`, and a multiplier named by a same-file `const ZERO` (#19595).

## When

The exact diff is analyzed.

## Then

The finding does not read `exposed`: every asserted value is the same on both
versions, so no boundary is observed.

## Must Not

- Pair a boundary row with an assertion whose operand folds the owner's value
  to a constant, however the fold is spelled.
