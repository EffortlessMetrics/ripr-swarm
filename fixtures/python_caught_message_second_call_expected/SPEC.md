# Fixture: python_caught_message_second_call_expected

Spec: RIPR-SPEC-0238

## Given

The message of a `raise` changed. The test compares `str(caught.value)` with
`message_of(-1)`, which calls the changed function again and returns the
text it catches. Both sides change together, so the test passes before and
after the edit.

## When

`cargo xtask fixtures python_caught_message_second_call_expected`

## Then

The finding is `weakly_exposed`, as for a test that checks only the class
(#20586).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:checks.py:python_preview:v1-6c659f1f -> weakly_exposed
```

## Must Not

- Read `exposed` from a comparison of the changed message with itself.
