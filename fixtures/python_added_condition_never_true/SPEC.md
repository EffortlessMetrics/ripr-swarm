# Fixture: python_added_condition_never_true

Spec: RIPR-SPEC-0260

## Given

`total` gains `if limit > 2: return -1` ahead of its unchanged `return`. The only related call passes `limit=2`, so the added condition is false and the call runs the code it ran before the change.

## When

`cargo xtask fixtures python_added_condition_never_true`

## Then

Both added lines are `weakly_exposed`; the header names `limit > 2` as the missing input (#21599).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:b6856940 -> weakly_exposed
probe:src_shop.py:python_preview:9b5caa19 -> weakly_exposed
```

## Must Not

Credit an added condition, or the arm behind it, from a call that leaves the condition false.
