# Fixture: typescript_for_of_filled_array_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the body of the first-level `for (const x of xs)` of
`sum(xs)`. The only related test calls `sum([1, 2])` and asserts the exact
value `6`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding: the array literal argument has two elements, so the
loop body runs and the exact assertion observes its result. This is the
control for `typescript_for_of_empty_array_argument`.

Separate executed evidence (not a ripr claim): vitest 3.2.4 on this tree
passes with `x * 2` and fails with `x * 3`.

## Must Not

- Withdraw credit for a loop body the related call runs.
- Infer a runtime mutation result from static evidence.
