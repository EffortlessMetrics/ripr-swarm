# Fixture: python_computed_field_beside_the_read_one

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`total` returns `Total(net=price, lines=1)`, a `NamedTuple`. A test calls `total(3)` and asserts only `result.lines == 1`.

## When

`net=price` changes to `net=price + 1`. The test passes on both versions.

## Then

One `weakly_exposed` finding (#23283).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:app_svc.py:python_preview:a2a4bbf6 -> weakly_exposed
```

## Must Not

Credit the assertion because it reads the result of the changed function.
