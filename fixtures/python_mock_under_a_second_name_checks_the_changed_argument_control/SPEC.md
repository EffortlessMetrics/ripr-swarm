# Fixture: python_mock_under_a_second_name_checks_the_changed_argument_control

Spec: RIPR-SPEC-0238

## Given

`price` finds a row through its `api` and doubles the amount. The test passes a mock, sets the answer of `find` through a second name, `find = api.find`, and checks the call through that name.

## When

`api.find(item, currency="eur")` becomes `api.find(item, currency="usd")`.

## Then

One `exposed` finding: the test fails for the other currency.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:f98d7534 -> exposed
```

## Must Not

Lower a change that the test notices.
