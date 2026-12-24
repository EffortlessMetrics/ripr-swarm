# Fixture: literal_row_const_fold

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. Each test runs rows whose
asserted value folds the owner's result through a closed literal fold: a
multiplier named by a same-file `const ZERO: u32 = 1 - 1;`, an inline
`* (1 - 1)`, and a `.pow(1 - 1)` (#19988).

## When

The exact diff is analyzed.

## Then

The finding does not read `exposed`: every asserted value is the same on both
versions, so no boundary is observed.

## Must Not

- Pair a boundary row with an assertion whose operand folds the owner's value
  to a constant through a closed literal fold.
