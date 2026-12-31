# Fixture: python_stub_ignores_the_changed_argument

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`price` fetches a row through its `api` and doubles the amount. The test hands it a `Mock()` whose `fetch` returns one row for every call, and asserts the result.

## When

`api.fetch(item, currency="eur")` becomes `api.fetch(item, currency="usd")`.

## Then

One `weakly_exposed` finding: the test passes on both versions (#23305).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:ad055856 -> weakly_exposed
```

## Must Not

Credit the check of the result, which the argument cannot change.
