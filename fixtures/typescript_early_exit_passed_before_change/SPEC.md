# Fixture: typescript_early_exit_passed_before_change

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978 (control).

## Given

The same module as `typescript_early_exit_taken_before_change`, except that
the test calls `tier(50)` and asserts `"big50"`: the call leaves `p < 10`
unmet and reaches the changed line.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding: the exact assertion observes the value the changed
line returns. Reading an early exit before the line must not withdraw credit
from a call that gets past it.

Separate executed evidence (not a ripr claim): vitest 5.1.2 on this tree
passes with `"big" + p` and fails with `"BIG" + p`.

## Must Not

- Demote a call whose literal input gets past the early exit.
- Infer a runtime mutation result from static evidence.
