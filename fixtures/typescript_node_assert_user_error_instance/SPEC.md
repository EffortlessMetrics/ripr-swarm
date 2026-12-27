# Fixture: typescript_node_assert_user_error_instance

Spec: RIPR-SPEC-0243

Additional contract: #17576.

## Given

`parse` throws a user class `new ParseError('invalid media type')`; the change makes the message `'invalid media-type'`. A `node:test` test asserts `assert.throws(() => parse('text'), new ParseError('invalid media type'))`. A user class constructor may rewrite the message it is given, so ripr does not read the instance as a pinned message (the real test run fails here, so this is a conservative miss).

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `weakly_exposed` with a broad error oracle, and the next step names `assert.throws`, not Jest `toThrow`. The honesty corpus independently rejects promotion to `exposed`.

## Must Not

- Read a user class instance as a pinned message.
- Tell the user to add a payload to Jest `toThrow` in a `node:test` suite.
- Infer a runtime mutation result from static evidence.
