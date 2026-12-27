# Fixture: typescript_each_rows_leave_guard_unmet

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the return inside `if (vip)` of `tier(p, vip)`. The only
related test is `it.each([[5, false, "base5"], [6, false, "base6"]])` whose
callback asserts `expect(tier(p, vip)).toBe(want)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: the callback runs once per row and no
row passes a truthy `vip`, so the changed line never runs under the tests.
The unentered-guard reader (#8569) reads each row of an inline literal table
as the call's inputs.

Separate executed evidence (not a ripr claim): vitest 3.2.4 on this tree
passes with `"vip"` and with `"VIP"`.

## Must Not

- Promote the exact assertions of the rows into credit for the untaken arm.
- Infer a runtime mutation result from static evidence.
