# Fixture: javascript_node_assert_message_duplicate_throw_helper

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

A CommonJS `parse(header)` throws the pinned message through a local
`fail(message)` helper on an empty header and throws `new TypeError('invalid
media-type')` when the header lacks a slash. Its only `node:test` test runs
`assert.throws(() => parse(''), { message: 'invalid media type' })`, which
reaches the helper path.

## When

The second throw's message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_node_assert_message_duplicate_throw_helper
```

## Then

The helper call still throws the pinned message, so the test can pass on both
versions without reaching the changed line (#18995). The changed line reads
`weakly_exposed` with broad error evidence.

## Must Not

- Credit the `{ message }` payload as an exact error oracle for this change.
- Report the change `exposed`.
- Claim a runtime result from this static fixture.