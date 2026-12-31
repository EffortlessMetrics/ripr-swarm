# Fixture: typescript_constant_assert_other_key

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22926.

## Given

`src/k.js` exports the constant `codes = { A: 500, B: 1 }`, and the change
makes `A` 501. The only related test is a node:test test that checks
`assert.strictEqual(codes.B, 1)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `weakly_exposed` finding. The assertion reads another key, so it passes
whatever `A` is. `typescript_constant_assert_strict_equal` is the credited
control.

Separate executed evidence (not a ripr claim): the test passes with both 500
and 501.

## Must Not

- Promote the check of `codes.B` into credit for the change of `codes.A`.
- Infer a runtime mutation result from static evidence.
