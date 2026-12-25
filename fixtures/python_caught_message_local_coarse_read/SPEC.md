# Fixture: python_caught_message_local_coarse_read

Spec: RIPR-SPEC-0238

## Given

The message of a `raise` changed. The test keeps `str(caught.value)` in
`message` and checks only that it contains `negative`, which the old text
does too.

## When

`cargo xtask fixtures python_caught_message_local_coarse_read`

## Then

The finding is not `exposed` (#20586).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:checks.py:python_preview:v1-6c659f1f -> weakly_exposed
```

## Must Not

- Credit a check that both messages pass.
