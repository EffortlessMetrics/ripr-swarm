# Fixture: python_sorted_reorder_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`pair` changes `return [n, 1]` to `return [1, n]`. The only test asserts `sorted(pair(2)) == [1, 2]`. The real test passes on the old and the new code.

## When

`cargo xtask fixtures python_sorted_reorder_no_exposed_credit`

## Then

The finding is `weakly_exposed`: `sorted(...)` hides the order of the result, and the edit only reorders the elements of the returned display (rule 30, #17968).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:34fb8517 -> weakly_exposed
```

## Must Not

Credit a reorder-only edit as `exposed` through an assertion that sorts the result first.
