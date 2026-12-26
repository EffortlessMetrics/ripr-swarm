# Fixture: python_added_condition_true_control

Spec: RIPR-SPEC-0260

## Given

`total` gains `if limit > 2: return -1` ahead of its unchanged `return`. One related call passes `limit=3`, which makes the added condition true and asserts the arm's result.

## When

`cargo xtask fixtures python_added_condition_true_control`

## Then

Both added lines stay `exposed` (#21599).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:b6856940 -> exposed
probe:src_shop.py:python_preview:9b5caa19 -> exposed
```

## Must Not

Withhold credit when an observed input makes the added condition true.
