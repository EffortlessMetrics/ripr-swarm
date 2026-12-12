# Fixture: typescript_text_length_guard_skipped_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17978.

## Given

The changed line is the return inside `if (s.length === 0)` of `size(s)`. The
only related test calls `size("abc")` and asserts the exact value `3`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `reachable_unrevealed` finding: the text literal `"abc"` has length 3, so
the only related call leaves `s.length === 0` unmet and the changed line never
runs under the tests. The unentered-guard reader (#8569) reads the length of a
text literal argument.

Separate executed evidence (not a ripr claim): vitest 5.1.2 on this tree
passes with `return 0;` and with `return 1;`.

## Must Not

- Promote the exact assertion on `size("abc")` into credit for the untaken
  arm.
- Infer a runtime mutation result from static evidence.
