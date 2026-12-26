# Fixture: typescript_inlined_helper_leaves_guard_unmet

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the return inside `if (vip)` of `tier(p, vip)`. The only
related test calls the same-file helper `check(5, false, "base5")`, whose
body is `expect(tier(p, vip)).toBe(want)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: the helper call reads as its assertion
with the literal arguments (#9636), and `tier(5, false)` leaves `vip` unmet.
The helper declaration is the only other place the test file names the
owner, and no call of the helper remains outside the tests.

Separate executed evidence (not a ripr claim): vitest 3.2.4 on this tree
passes with `"vip"` and with `"VIP"`.

## Must Not

- Promote the exact assertion the helper runs into credit for the untaken arm.
- Infer a runtime mutation result from static evidence.
