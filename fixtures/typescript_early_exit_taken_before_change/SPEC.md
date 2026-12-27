# Fixture: typescript_early_exit_taken_before_change

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

`tier(p)` returns from a first-level `if (p < 10) { return "base" + p; }` and
otherwise falls through to the changed line, `return "BIG" + p;`. The only
related test calls `tier(5)` and asserts the exact value `"base5"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: the only related call satisfies `p < 10`
and returns before the changed line, so the line never runs under the tests.
The early exit is read as one more condition the call must leave unmet, by the
same reader that decides an enclosing `if` arm (#8569).

Separate executed evidence (not a ripr claim): vitest 5.1.2 on this tree
passes with `"big" + p` and with `"BIG" + p`.

## Must Not

- Promote the exact assertion on `tier(5)` into credit for a line that call
  returns before.
- Infer a runtime mutation result from static evidence.
