# Fixture: typescript_braceless_if_for_of_empty_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20152.

## Given

The changed line is the body of a braced `for (const x of xs)` that is the
one statement of a braceless first-level `if (xs)` in `sum(xs)`. The only
related test calls `sum([])` and asserts the exact value `0`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: an empty array literal argument has no
element, so the loop body never runs under the tests. The unentered-guard
reader (#8569) reads both the braceless `if` condition and the loop head as
`xs.length > 0` at a first-level statement that only inert declarations
precede.

## Must Not

- Promote the exact assertion on `sum([])` into credit for the loop body.
- Infer a runtime mutation result from static evidence.