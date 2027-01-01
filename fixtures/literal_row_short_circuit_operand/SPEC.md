# Fixture: literal_row_short_circuit_operand

Spec: RIPR-SPEC-0197

## Given

`over2` changed from `a > 10 && b > 10` to `a >= 10 && b > 10`. The only pin is
`assert_eq!(over2(10, 10), false)` (#19523).

## When

The exact diff is analyzed.

## Then

Neither finding reads `exposed`: `b > 10` is false on that call, so both
versions return `false`. The return-value finding reads `propagation_unknown`.

## Must Not

- Count a boundary row as observing the changed operand when the other operand
  of the `&&` keeps it from deciding the result.
