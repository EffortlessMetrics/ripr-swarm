# Fixture: python_caught_message_built_expected_control

Spec: RIPR-SPEC-0238

## Given

The message of a `raise` changed. The test compares `str(caught.value)` with
text it builds with `str.format`, so it fails on the old message.

## When

`cargo xtask fixtures python_caught_message_built_expected_control`

## Then

The finding is `exposed`: building the expected text calls nothing of the
project (#20586).

## Must Not

- Withhold credit because the expected value holds a call.
