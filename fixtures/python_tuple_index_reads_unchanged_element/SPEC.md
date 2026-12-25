# Fixture: python_tuple_index_reads_unchanged_element

Spec: RIPR-SPEC-0238

## Given

`span` returns `low, high + 1` where it returned `low, high`. The test reads
the first element of the returned tuple and the number of elements. It passes
before and after the edit.

## When

`cargo xtask fixtures python_tuple_index_reads_unchanged_element`

## Then

The finding reads `weakly_exposed`: neither assertion reads the second
element (#20312).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:f9f19990 -> weakly_exposed
```

## Must Not

The exact comparison of an unchanged element must not make the finding read
`exposed`.
