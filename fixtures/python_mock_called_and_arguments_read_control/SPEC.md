# Fixture: python_mock_called_and_arguments_read_control

Spec: RIPR-SPEC-0238

## Given

`notify` sends through its `client` and returns `True`. The test hands it a `Mock()`, asserts the result, that it was called once, and `call_args.kwargs["timeout"] == 5`.

## When

`client.send(user, timeout=5)` becomes `client.send(user, timeout=10)`.

## Then

One `exposed` finding, as before #23232: the test reads the argument.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:78347fe9 -> exposed
```

## Must Not

Lower a change that the test notices.
