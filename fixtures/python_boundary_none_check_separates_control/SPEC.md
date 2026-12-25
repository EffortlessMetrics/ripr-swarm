# Fixture: python_boundary_none_check_separates_control

Spec: RIPR-SPEC-0028

## Given

`label(n)` returns `"big"` when `n > 5` and `None` otherwise. The edit changes the comparison to `n >= 5`. The test binds `label(5)`, asserts `result is None`, and then asserts `label(9) == "big"`.

## When

`cargo xtask fixtures python_boundary_none_check_separates_control`

## Then

The finding reads `exposed`: the two branches of `label` differ in exactly what the `None` check reads, and the test fails on the new code (#20311).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_label.py:python_preview:c4e07f6e -> exposed
```

## Must Not

Withhold credit from a `None` check when one branch of the function returns `None`.
