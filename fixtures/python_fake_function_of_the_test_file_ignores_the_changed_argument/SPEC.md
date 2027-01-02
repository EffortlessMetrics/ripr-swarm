# Fixture: python_fake_function_of_the_test_file_ignores_the_changed_argument

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`price` finds a row through its `api` and doubles the amount. The test file defines a function `find` that returns one row for every call, and the test passes it in a namespace.

## When

`api.find(item, currency="eur")` becomes `api.find(item, currency="usd")`.

## Then

One `weakly_exposed` finding: the test passes on both versions (#23368).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:f98d7534 -> weakly_exposed
```

## Must Not

Credit the check of the result, which the argument cannot change.
