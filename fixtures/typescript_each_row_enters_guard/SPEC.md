# Fixture: typescript_each_row_enters_guard

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the return inside `if (vip)` of `tier(p, vip)`. The only
related test is `it.each([[5, false, "base5"], [6, true, "vip"]])` whose
callback asserts `expect(tier(p, vip)).toBe(want)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding: the second row passes `vip = true`, enters the guard
and asserts the changed return exactly. This is the control for
`typescript_each_rows_leave_guard_unmet`.

Separate executed evidence (not a ripr claim): vitest 3.2.4 on this tree
passes with `"vip"` and fails with `"VIP"`.

## Must Not

- Withdraw credit for an arm one table row enters.
- Infer a runtime mutation result from static evidence.
