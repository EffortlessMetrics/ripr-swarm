# Fixture: python_fake_function_of_the_test_file_reads_the_changed_argument_control

Spec: RIPR-SPEC-0238

## Given

`price` finds a row through its `api` and doubles the amount. The test file defines a function `find` that looks the amount up by currency, and the test passes it in a namespace.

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
