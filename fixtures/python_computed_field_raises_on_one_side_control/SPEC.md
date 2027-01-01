# Fixture: python_computed_field_raises_on_one_side_control

Spec: RIPR-SPEC-0238

## Given

The function of `python_computed_field_beside_the_read_one`. This test calls `total("3")` and asserts only `result.lines == 1`.

## When

`net=price` changes to `net=price + 1`, which raises for a string. The test passes on the old version and fails on the new one.

## Then

One `exposed` finding (#23283).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:a2a4bbf6 -> exposed
```

## Must Not

Withhold credit because the test reads another field: it notices the error.
