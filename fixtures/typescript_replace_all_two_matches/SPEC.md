# Fixture: typescript_replace_all_two_matches

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #19680 (control).

## Given

`slug` returns `s.replaceAll("-", "_")`, edited to `s.replace("-", "_")`; the same edit as `typescript_replace_all_one_match`, but the test asserts `slug("a-b-c")`: with two matches, `replace` returns `"a_b-c"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `exposed` finding: the asserted call evaluates to different values on the old and the new returned expression, so the exact assertion observes the edit.

Separate executed evidence (not a ripr claim): node evaluates the old and the new expression on the asserted input to ["a_b_c","a_b-c"].

## Must Not

- Demote an assertion on an input the edit changes.
- Infer a runtime mutation result from static evidence.
