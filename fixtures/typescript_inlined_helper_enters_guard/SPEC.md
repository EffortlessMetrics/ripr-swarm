# Fixture: typescript_inlined_helper_enters_guard

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the return inside `if (vip)` of `tier(p, vip)`. The only
related test calls the same-file helper `check(5, true, "vip")`, whose body
is `expect(tier(p, vip)).toBe(want)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding: the helper call passes `vip = true`, enters the guard
and asserts the changed return exactly. This is the control for
`typescript_inlined_helper_leaves_guard_unmet`.

Separate executed evidence (not a ripr claim): vitest 3.2.4 on this tree
passes with `"vip"` and fails with `"VIP"`.

## Must Not

- Withdraw credit for an arm the helper call enters.
- Infer a runtime mutation result from static evidence.
