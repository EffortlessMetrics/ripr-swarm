# Fixture: python_mock_under_a_second_name_ignores_the_changed_argument

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`price` finds a row through its `api` and doubles the amount. The test passes a mock and sets the answer of `find` through a second name, `find = api.find`.

## When

`api.find(item, currency="eur")` becomes `api.find(item, currency="usd")`.

## Then

One `weakly_exposed` finding: the test passes on both versions (#23350).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:f98d7534 -> weakly_exposed
```

## Must Not

Credit the check of the result, which the argument cannot change.
