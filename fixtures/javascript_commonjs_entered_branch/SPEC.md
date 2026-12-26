# Fixture: javascript_commonjs_entered_branch

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #17977 (control).

## Given

The same CommonJS module and test file as
`javascript_commonjs_untaken_branch`, except that the test calls `price(200)`
and asserts `600`: the call satisfies `q > 100` and enters the changed arm.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `exposed` finding with `language = "javascript"`: the exact assertion
observes the value the changed line returns. Reading file-level `require`
bindings like imports must not withdraw credit from a call that enters the arm.

Separate executed evidence (not a ripr claim): `node --test` on this tree
passes with `q * 3` and fails with `q * 4`.

## Must Not

- Demote a call whose literal input enters the changed arm.
- Relabel JavaScript findings as TypeScript.
- Infer a runtime mutation result from static evidence.
