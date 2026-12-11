# Fixture: typescript_case_call_dropped_changed_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17985 (control).

## Given

The same owner and edit as `typescript_case_call_dropped_fixed_point`, but
the test asserts `norm("ABC")` is `"abc"`: the dropped call changes that input.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `exposed` finding: the asserted call evaluates to different values on the
old and the new returned expression, so the exact assertion observes the edit.

Separate executed evidence (not a ripr claim): the vitest run on this tree
passes with `s.toLowerCase()` and fails with `s`.

## Must Not

- Demote an assertion on an input the dropped call changes.
- Infer a runtime mutation result from static evidence.
