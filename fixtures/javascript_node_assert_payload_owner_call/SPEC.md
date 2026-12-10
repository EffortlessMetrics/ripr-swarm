# Fixture: javascript_node_assert_payload_owner_call

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

A CommonJS module exports `parse` and `parseStrict`; each throws
`new TypeError('invalid media type')`. The `node:test` test runs
`assert.throws(() => parse('text'), { message: 'invalid media type' })` and
also calls `parseStrict('a')` in another assertion.

## When

The message thrown by `parse` changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_node_assert_payload_owner_call
```

## Then

This is the control for #18869: the error payload observes a `parse` call,
so it keeps its exact error credit and the change stays `exposed` (a real
`node --test` run passes before the edit and fails after it).

## Must Not

- Demote an error payload that observes the owner because the test calls
  another function elsewhere.
- Claim a runtime result from this static fixture.
