# Fixture: python_branch_returned_lists_differing_index_control

Spec: RIPR-SPEC-0238

## Given

`tier(n)` returns `["gold", n]` when `n > 5` and `["base", n]` otherwise. The edit changes the comparison to `n >= 5`. The test asserts `tier(5)[0] == "base"`.

## When

`cargo xtask fixtures python_branch_returned_lists_differing_index_control`

## Then

The finding reads `exposed`: index 0 is where the two returned lists differ, and the test fails on the new code (#20316).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:caac000c -> exposed
```

## Must Not

Withhold credit from a read of an index where the returned lists differ.
