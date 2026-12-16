# Fixture: javascript_strict_equal_type_changing_edit

Spec: RIPR-SPEC-0247

Additional contract: RIPR-SPEC-0108; #17991.

## Given

A CommonJS owner `port(env)` returns `parseInt(env.PORT, 10)`. The change
drops the conversion: `return env.PORT;`. The only test uses the strict
assertion `assert.strictEqual(port({ PORT: '8080' }), 8080)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The return-value finding is `exposed` and the test's oracle reads
`exact_value` / strong: `strictEqual` compares the type as well as the
value. This is the control for
`javascript_loose_equal_type_changing_edit`, where the same change under
the loose `assert.equal` reads `weakly_exposed`.

Separate executed evidence, recorded when the fixture was added
(`node --test`, node 22): this test exits 0 on the old line and exits 1 on
the new line.

The honesty corpus independently requires this control to stay `exposed`.

## Must Not

- Withhold credit from a strict equality assertion when the value's type
  changes.
- Infer a runtime mutation result from static evidence.
