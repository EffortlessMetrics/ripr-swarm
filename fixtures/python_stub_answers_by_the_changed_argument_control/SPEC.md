# Fixture: python_stub_answers_by_the_changed_argument_control

Spec: RIPR-SPEC-0238

## Given

`price` fetches a row through its `api` and doubles the amount. The test hands it a `Mock()` whose `fetch` looks the row up by currency, and asserts the result.

## When

`api.fetch(item, currency="eur")` becomes `api.fetch(item, currency="usd")`.

## Then

One `exposed` finding, as before #23305: the test fails for the other currency.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:ad055856 -> exposed
```

## Must Not

Lower a change that the test notices.
