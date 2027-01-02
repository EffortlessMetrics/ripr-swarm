# Fixture: python_stub_class_answers_by_the_changed_argument_control

Spec: RIPR-SPEC-0238

## Given

`price` finds a row through its `api` and doubles the amount. The test file defines a class `Api` whose `find` looks the row up by currency. The test hands an instance to `price` and asserts the result.

## When

`api.find(item, currency="eur")` becomes `api.find(item, currency="usd")`.

## Then

One `exposed` finding, as before #23305: the test fails for the other currency.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:f98d7534 -> exposed
```

## Must Not

Lower a change that the test notices.
