# Fixture: python_equal_answers_all_calls

Spec: RIPR-SPEC-0238

## Given

A lower limit changes from `0` to `1` in `return max(amount, 0)`. The only test
calls the function with `5`, which both versions return.

## When

`cargo xtask fixtures python_equal_answers_all_calls`

## Then

The finding is `weakly_exposed`. It names the call and its one value, and asks
for an input where the two expressions differ.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:41b8cd0b -> weakly_exposed
```

## Must Not

Do not read `exposed` from an exact assertion on a value the edit leaves as it
was.
