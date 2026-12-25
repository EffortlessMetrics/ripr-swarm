# Fixture: typescript_for_of_empty_const_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20152.

## Given

The changed line is the body of the first-level `for (const x of xs)` of
`sum(xs)`. The only related test binds `const empty: number[] = [];` and
calls `sum(empty)`, asserting the exact value `0`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: the `const` binds an empty array literal
and is mentioned nowhere else, so the loop body never runs under the tests.
The unentered-guard reader (#8569) resolves the qualifying test-body `const`
to its literal before evaluating the loop head as `xs.length > 0`.

## Must Not

- Promote the exact assertion on `sum(empty)` into credit for the loop body.
- Resolve a rebound, mutated or further-mentioned `const` the same way.
- Infer a runtime mutation result from static evidence.