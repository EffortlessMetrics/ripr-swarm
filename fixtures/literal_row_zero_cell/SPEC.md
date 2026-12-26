# Fixture: literal_row_zero_cell

Spec: RIPR-SPEC-0197

## Given

`dbl` changed from `qty * 2` to `qty * 3`. The test runs the single row
`[(0, 0)]` through `assert_eq!(dbl(q), e)` (#19523).

## When

The exact diff is analyzed.

## Then

The return-value finding reads `weakly_exposed`: `0 * 2` and `0 * 3` are both
`0`, so the cell cannot tell the versions apart. The plain form
`assert_eq!(dbl(0), 0)` reads the same.

## Must Not

- Credit a table cell at which both versions return the same value.
