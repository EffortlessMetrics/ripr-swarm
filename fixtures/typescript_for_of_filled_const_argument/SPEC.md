# Fixture: typescript_for_of_filled_const_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20152.

## Given

The changed line is the body of the first-level `for (const x of xs)` of
`sum(xs)`. The only related test binds `const xs: number[] = [1];` and calls
`sum(xs)`, asserting the exact value `3`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The loop body runs once and the exact assertion observes the changed
multiplier, so the finding keeps its exposed credit: resolving the
qualifying test-body `const` to `[1]` does not withdraw credit.

## Must Not

- Withdraw credit from a call whose resolved array literal is non-empty.
- Infer a runtime mutation result from static evidence.