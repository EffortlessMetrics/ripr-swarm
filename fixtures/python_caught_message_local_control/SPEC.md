# Fixture: python_caught_message_local_control

Spec: RIPR-SPEC-0238

## Given

The message of a `raise` changed. The test keeps `str(caught.value)` in
`message` and compares `message` with the new text, so it fails on the old
one.

## When

`cargo xtask fixtures python_caught_message_local_control`

## Then

The finding is `exposed`, as with `assert str(caught.value) == ...` written
directly (#20586).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:checks.py:python_preview:v1-6c659f1f -> exposed
```

## Must Not

- Ask for an assertion on the message, which the test already has.
