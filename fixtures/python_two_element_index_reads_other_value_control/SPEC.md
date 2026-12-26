# Fixture: python_two_element_index_reads_other_value_control

Spec: RIPR-SPEC-0028

## Given

The same edit under a guard that `names` holds two elements. The test passes
before the edit and reports a difference after it.

## When

`cargo xtask fixtures python_two_element_index_reads_other_value_control`

## Then

The finding reads `exposed`: the first and the last of two elements differ
(#20916).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:1d1706e0 -> exposed
```

## Must Not

The rule for a one-element list must not withhold credit under another
length.
