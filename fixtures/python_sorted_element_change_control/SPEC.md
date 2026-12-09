# Fixture: python_sorted_element_change_control

Spec: RIPR-SPEC-0238

## Given

`pair` changes `return [n, 1]` to `return [n, 3]`. The only test asserts `sorted(pair(2)) == [1, 2]`. The real test fails on the new code.

## When

`cargo xtask fixtures python_sorted_element_change_control`

## Then

The finding stays `exposed`: the edit changes an element value, which `sorted(...)` does not hide (rule 30, #17968). This is the control for `python_sorted_reorder_no_exposed_credit`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:f6cf9fd6 -> exposed
```

## Must Not

Withdraw credit because the assertion reads the result through `sorted(...)`.
