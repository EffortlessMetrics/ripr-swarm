# Fixture: typescript_strictness_pair_equal_values

Spec: RIPR-SPEC-0027

Additional contract: RIPR-SPEC-0108; #22428.

## Given

`same(a, b)` returns `a == b`, and the change makes it `a === b`. The only
related test calls `same(1, 1)` and asserts the exact value `true`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding: `1 == 1` and `1 === 1` are both `true`, so the
test passes on both versions. Only a pair that is loosely and not strictly
equal, such as `1` and `"1"` or `null` and `undefined`, tells them apart, and
the finding names one. `typescript_uvu_suite_runs`, whose test calls
`dequal(1, "1")`, is the credited control.

Separate executed evidence (not a ripr claim): the test passes on both
versions, since `1 == 1` and `1 === 1` agree.

## Must Not

- Promote the exact assertion on `same(1, 1)` into credit for the edit.
- Infer a runtime mutation result from static evidence.
