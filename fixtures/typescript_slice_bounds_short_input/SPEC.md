# Fixture: typescript_slice_bounds_short_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #19680.

## Given

`head` returns `s.slice(0, 10)`, edited to `s.slice(0, 8)`; the `slice` end bound edited from 10 to 8; the test asserts `head("abc")`, an input shorter than both bounds, on which both versions return `"abc"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `weakly_exposed` finding with the rule 18 reason: the asserted literal call returns the same value on the old and the new returned expression, and a longer or doubled probe input tells them apart, so the exact assertion does not observe the edit (#19680).

Separate executed evidence (not a ripr claim): node evaluates the old and the new expression on the asserted input to ["abc","abc"].

## Must Not

- Report `exposed` for an assertion on an input both versions agree on.
- Infer a runtime mutation result from static evidence.
