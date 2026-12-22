# Fixture: javascript_node_assert_message_duplicate_throw

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

A CommonJS `parse(header)` throws `new TypeError('invalid media type')` from
two guards: an empty header and a header without a slash. Its only
`node:test` test runs `assert.throws(() => parse(''), { message: 'invalid
media type' })`, which reaches the first guard.

## When

The second throw's message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_node_assert_message_duplicate_throw
```

## Then

The first, unchanged throw still throws the pinned message, so the test can
pass on both versions without reaching the changed line (a real `node --test`
run passes before and after the edit). The changed line reads
`weakly_exposed` with broad error evidence (#18868).

## Must Not

- Credit the `{ message }` payload as an exact error oracle for this change.
- Report the change `exposed`.
- Claim a runtime result from this static fixture.
