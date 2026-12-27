# Fixture: javascript_node_assert_error_instance_distinct_throw

Spec: RIPR-SPEC-0243
Spec: RIPR-SPEC-0108

## Given

A CommonJS `parse(header)` throws `new TypeError('empty media type')` for an
empty header and `new TypeError('invalid media type')` for a header without
a slash. Its only `node:test` test runs `assert.throws(() =>
parse('text'), new TypeError('invalid media type'))`.

## When

The second throw's message changes to `'invalid media-type'`. Run:

```bash
cargo xtask fixtures javascript_node_assert_error_instance_distinct_throw
```

## Then

This is the instance-form control for #18876: the other throw in `parse` has
a different literal message, so only the changed throw can produce the
pinned message and the change keeps `exposed` static evidence from the
exact error oracle (a real `node --test` run passes before the edit and
fails after it).

## Must Not

- Demote a built-in error instance payload because the owner has another
  throw with a different literal message.
- Claim a runtime result from this static fixture.
