# Fixture: literal_row_subtraction_agreement

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. The test runs the rows
`[(10, 0), (9, 0)]` through `assert_eq!(a - b, e)` where `a` and `b` are
both bound to `over(q) as u32` (#19988).

## When

The exact diff is analyzed.

## Then

Neither finding reads `exposed`: `a - b` is `0` on both versions, so the
asserted value does not carry the owner's result and no boundary is observed.

## Must Not

- Pair a boundary row with an assertion whose operand subtracts the
  owner's value from itself.
