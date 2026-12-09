# Fixture: typescript_text_length_guard_entered_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978 (control).

## Given

The same module as `typescript_text_length_guard_skipped_input`, except that
the test calls `size("")` and asserts `0`: the empty text enters the guard.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding: the exact assertion observes the value the changed
line returns. Reading the length of a text literal must not withdraw credit
from a call that enters the arm.

Separate executed evidence (not a ripr claim): vitest 5.1.2 on this tree
passes with `return 0;` and fails with `return 1;`.

## Must Not

- Demote a call whose literal input enters the changed arm.
- Infer a runtime mutation result from static evidence.
