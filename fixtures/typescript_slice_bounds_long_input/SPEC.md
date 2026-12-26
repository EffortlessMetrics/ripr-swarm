# Fixture: typescript_slice_bounds_long_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #19680 (control).

## Given

`head` returns `s.slice(0, 10)`, edited to `s.slice(0, 8)`; the same edit as `typescript_slice_bounds_short_input`, but the test asserts `head("abcdefghijkl")`: the new bound returns `"abcdefgh"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `exposed` finding: the asserted call evaluates to different values on the old and the new returned expression, so the exact assertion observes the edit.

Separate executed evidence (not a ripr claim): node evaluates the old and the new expression on the asserted input to ["abcdefghij","abcdefgh"].

## Must Not

- Demote an assertion on an input the edit changes.
- Infer a runtime mutation result from static evidence.
