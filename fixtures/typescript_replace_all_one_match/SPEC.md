# Fixture: typescript_replace_all_one_match

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #19680.

## Given

`slug` returns `s.replaceAll("-", "_")`, edited to `s.replace("-", "_")`; `replaceAll` edited to `replace`; the test asserts `slug("a-b")`, an input with one `-`, on which both versions return `"a_b"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `weakly_exposed` finding with the rule 18 reason: the asserted literal call returns the same value on the old and the new returned expression, and a longer or doubled probe input tells them apart, so the exact assertion does not observe the edit (#19680).

Separate executed evidence (not a ripr claim): node evaluates the old and the new expression on the asserted input to ["a_b","a_b"].

## Must Not

- Report `exposed` for an assertion on an input both versions agree on.
- Infer a runtime mutation result from static evidence.
