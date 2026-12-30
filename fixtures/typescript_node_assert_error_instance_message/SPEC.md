# Fixture: typescript_node_assert_error_instance_message

Spec: RIPR-SPEC-0243

Additional contract: #17576.

## Given

`parse` throws `new TypeError('invalid media type')`; the change makes the message `'invalid media-type'`. A `node:test` test asserts `assert.throws(() => parse('text'), new TypeError('invalid media type'))`. `node:assert` compares an `Error` instance payload's `name` and `message` with deep strict equality, so the test fails on the changed message (checked with `node --test` on node 22).

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed` with an `exact_error_variant` oracle: the instance payload pins the message as `{ name: 'TypeError', message: 'invalid media type' }` does, and it equals exactly one of the old and new messages.

## Must Not

- Read the built-in error instance as broad error evidence.
- Tell the user to add a payload to Jest `toThrow` in a `node:test` suite.
- Infer a runtime mutation result from static evidence.
