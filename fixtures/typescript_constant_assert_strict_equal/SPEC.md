# Fixture: typescript_constant_assert_strict_equal

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22926.

## Given

`src/k.js` exports the constant `codes = { A: 500, B: 1 }`, and the change
makes `A` 501. The only related test is a node:test test that checks
`assert.strictEqual(codes.A, 501)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

One `exposed` finding. The test reads the changed key as the actual value of an
exact assertion, the same way `expect(codes.A).toBe(501)` does.
`typescript_constant_assert_other_key` is the control that stays weak.

Separate executed evidence (not a ripr claim): the test passes with 501 and
fails with 500.

## Must Not

- Leave the node:assert check with no oracle while the same `expect(...)`
  check is credited.
- Infer a runtime mutation result from static evidence.
