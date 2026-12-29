# Fixture: literal_row_shadowed_owner

Spec: RIPR-SPEC-0197

## Given

`over` changed from `qty > 10` to `qty >= 10`. The integration test imports the
owner by glob, defines a local `mod other` whose `over` keeps the old `q > 10`,
and runs the rows `[(10, false), (11, true)]` through `assert_eq!(over(q), e)`
under a `use other::over;` written inside the `for` body (#19523).

## When

The exact diff is analyzed.

## Then

Neither finding reads `exposed`: the `use` in the row body rebinds `over`, so
the rows reach `other::over` and never the owner. The finding stays
`reachable_unrevealed`.

## Must Not

- Credit a literal-row table whose row body declares an item that may rebind
  the owner's name.
