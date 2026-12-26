# Fixture: typescript_nullish_guarded_param_boundary_unwitnessed

Spec: RIPR-SPEC-0243

## Given

`inRange` defaults its optional `maximum` with an opening guard,
`if (maximum == null) { maximum = minimum; minimum = 0; }`, then returns
`minimum <= value && value < maximum`. The edit changes `<` to `<=`. The tests
call `inRange(3, 0, 5)` and `inRange(7, 0, 5)`: both pass a literal `maximum`,
so neither enters the guard, and neither sits at `value == maximum`.

## When

`cargo xtask fixtures typescript_nullish_guarded_param_boundary_unwitnessed`

## Then

The finding reads `weakly_exposed` and asks for the boundary case. Rule 18
reads the returned expression on calls that skip every leading nullish guard,
and both asserted calls agree on the old and new expression (#18981).

## Must Not

Read `exposed` only because the owner writes a parameter inside its guard.
The RIPR-SPEC-0108 honesty corpus independently caps the finding at
`weakly_exposed`.
