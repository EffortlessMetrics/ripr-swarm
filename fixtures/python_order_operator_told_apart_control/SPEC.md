# Fixture: python_order_operator_told_apart_control

Spec: RIPR-SPEC-0028

## Given

The same edit with a test that calls `size(0)`. It passes before the edit and
not after it.

## When

`cargo xtask fixtures python_order_operator_told_apart_control`

## Then

The finding reads `exposed`: at 0 the two comparisons differ (#20411).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:3fd45dc7 -> exposed
```

## Must Not

The rule for changed operators must not withhold credit when one input tells
them apart.
