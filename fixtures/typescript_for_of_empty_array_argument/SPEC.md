# Fixture: typescript_for_of_empty_array_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the body of the first-level `for (const x of xs)` of
`sum(xs)`. The only related test calls `sum([])` and asserts the exact value
`0`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: an empty array literal argument has no
element, so the loop body never runs under the tests. The unentered-guard
reader (#8569) reads the loop head as `xs.length > 0` at a first-level
statement that only inert declarations precede.

Separate executed evidence (not a ripr claim): vitest 3.2.4 on this tree
passes with `x * 2` and with `x * 3`.

## Must Not

- Promote the exact assertion on `sum([])` into credit for the loop body.
- Infer a runtime mutation result from static evidence.
