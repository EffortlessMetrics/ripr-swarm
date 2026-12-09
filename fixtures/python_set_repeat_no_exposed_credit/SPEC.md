# Fixture: python_set_repeat_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`pair` changes `return [n, n]` to `return [n, n, n]`. The only test asserts `set(pair(2)) == {2}`. The real test passes on the old and the new code.

## When

`cargo xtask fixtures python_set_repeat_no_exposed_credit`

## Then

The finding is `weakly_exposed`: `set(...)` hides how often an element repeats, and the edit keeps the distinct elements of the returned display (rule 30, #17968).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:a0eb686b -> weakly_exposed
```

## Must Not

Credit a repeat-count edit as `exposed` through an assertion that reads the result as a set.
