# Fixture: python_order_operator_same_answer

Spec: RIPR-SPEC-0028

## Given

`n <= 1` is changed to `n == 1`. The test calls `size(1)` and `size(2)`, and
both comparisons give the same answer for each. It passes before and after the
edit.

## When

`cargo xtask fixtures python_order_operator_same_answer`

## Then

The finding reads `weakly_exposed` and names `n < 1` as the missing input
(#20411).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:3fd45dc7 -> weakly_exposed
```

## Must Not

The exact comparisons at 1 and 2 must not make the finding read `exposed`.
