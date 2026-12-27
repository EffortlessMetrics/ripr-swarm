# Fixture: literal_row_folded_oracle

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. The test runs the rows
`[(10, 0), (9, 0)]` through `assert_eq!(over(q) as u32 * 0, e)` (#19523).

## When

The exact diff is analyzed.

## Then

Neither finding reads `exposed`: `x * 0` is `0` on both versions, so the
asserted value does not carry the owner's result and no boundary is observed.

## Must Not

- Pair a boundary row with an assertion whose operand folds the owner's value
  to a constant.
