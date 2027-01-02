# Fixture: python_mock_called_not_with_what

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`notify` sends through its `client` and returns `True`. The test hands it a `Mock()`, asserts the result and `client.send.assert_called_once()`.

## When

`client.send(user, timeout=5)` becomes `client.send(user, timeout=10)`.

## Then

One `weakly_exposed` finding: the test passes on both versions (#23232).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:78347fe9 -> weakly_exposed
```

## Must Not

Credit the check of the result, which cannot carry the argument.
