# Fixture: javascript_node_assert_payload_other_function

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

A CommonJS module exports `parse` and `parseStrict`; each throws
`new TypeError('invalid media type')`. The only `node:test` test checks
`parse('Text/HTML')` with `assert.strictEqual` and runs
`assert.throws(() => parseStrict(''), { message: 'invalid media type' })`.

## When

The message thrown by `parse` changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_node_assert_payload_other_function
```

## Then

The test relates to `parse` through its `strictEqual` call, but the error
payload observes `parseStrict`, which throws its own error. That payload
does not pin the changed `parse` message (a real `node --test` run passes
before and after the edit), so the change reads `weakly_exposed` with broad
error evidence (#18869).

## Must Not

- Credit an error payload whose observed call is another function.
- Report the change `exposed`.
- Claim a runtime result from this static fixture.
