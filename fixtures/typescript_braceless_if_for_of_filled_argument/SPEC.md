# Fixture: typescript_braceless_if_for_of_filled_argument

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20152.

## Given

The changed line is the body of a braced `for (const x of xs)` that is the
one statement of a braceless first-level `if (xs)` in `sum(xs)`. The only
related test calls `sum([1])` and asserts the exact value `3`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The `if` is entered and the loop body runs once, and the exact assertion
observes the changed multiplier, so the finding keeps its exposed credit.

## Must Not

- Withdraw credit from a call that enters the braceless `if` with a
  non-empty array.
- Infer a runtime mutation result from static evidence.