# Fixture: python_branch_returned_lists_length_read

Spec: RIPR-SPEC-0238

## Given

`tier(n)` returns `["gold", n]` when `n > 5` and `["base", n]` otherwise. The edit changes the comparison to `n >= 5`. The test asserts `len(tier(5)) == 2`.

## When

`cargo xtask fixtures python_branch_returned_lists_length_read`

## Then

The finding reads `weakly_exposed`: both returned lists hold two elements, so the length is 2 whichever list the condition chooses, and the test passes on both versions (#20316).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:caac000c -> weakly_exposed
```

## Must Not

Credit a changed condition as `exposed` through a read of the length, or of an element every returned list shares, when the condition only chooses between same-length returned list literals.
