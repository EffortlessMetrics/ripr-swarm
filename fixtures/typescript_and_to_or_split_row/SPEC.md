# Fixture: typescript_and_to_or_split_row

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17985 (control).

## Given

The same owner and edit as `typescript_and_to_or_agreeing_rows`, but the test
asserts `ok(true, false)` is `false`: `&&` and `||` differ on that row.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `exposed` finding: the asserted call evaluates to different values on the
old and the new returned expression, so the exact assertion observes the edit.

Separate executed evidence (not a ripr claim): the vitest run on this tree
passes with `a && b` and fails with `a || b`.

## Must Not

- Demote an assertion on a row where the operators differ.
- Infer a runtime mutation result from static evidence.
