# Fixture: typescript_ava_throws_instanceof_message

Spec: RIPR-SPEC-0243

Additional contract: #17576.

## Given

`requireMapper` throws `new TypeError('Mapper function is required')`; the change makes the message `'Mapper function required'`. An AVA test asserts `t.throws(() => requireMapper(undefined), {instanceOf: TypeError, message: 'Mapper function is required'})`. AVA compares `message` by equality, so the test fails on the changed message (checked with AVA 6 on node 22).

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed` with an `exact_error_variant` oracle: the `instanceOf` class does not stop the literal `message` from pinning the change.

## Must Not

- Read the class reference in `instanceOf` as a variable that makes the expectation dynamic.
- Tell the user to add a payload to Jest `toThrow` in an AVA suite.
- Infer a runtime mutation result from static evidence.
