# Fixture: literal_row_cast_argument

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. The only call is
`assert_eq!(over(-1i64 as u32), true)` (#19523).

## When

The exact diff is analyzed.

## Then

The return-value finding reads `infection_unknown`: ripr does not resolve what
the cast yields, so no related call is shown to reach the changed boundary.
The predicate finding stays `weakly_exposed`.

## Must Not

- Count a cast argument whose value is not resolved as activating the changed
  boundary.
