# Fixture: typescript_node_assert_message_object_class_swap

Spec: RIPR-SPEC-0243

Additional contract: #17576.

## Given

`parse` throws `new TypeError('invalid media type')`; the change throws `new RangeError('invalid media type')`, with the same message. A `node:test` test asserts `assert.throws(() => parse('text'), { message: 'invalid media type' })`. The object checks only the message, so the test passes on both versions (checked with `node --test` on node 22).

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`, never `exposed`: when the thrown message is the same on both sides, a payload without a class check cannot tell the versions apart. The honesty corpus independently rejects promotion to `exposed`, even if the golden report is regenerated.

## Must Not

- Credit a message-only payload for a change that keeps the thrown message.
- Infer a runtime mutation result from static evidence.
