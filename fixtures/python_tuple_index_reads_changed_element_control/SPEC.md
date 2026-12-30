# Fixture: python_tuple_index_reads_changed_element_control

Spec: RIPR-SPEC-0238

## Given

`span` returns `low, high + 1` where it returned `low, high`. The test reads
the second element of the returned tuple. It passes before the edit and
reports a difference after it.

## When

`cargo xtask fixtures python_tuple_index_reads_changed_element_control`

## Then

The finding reads `exposed`: the assertion reads the changed element
(#20312).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:f9f19990 -> exposed
```

## Must Not

The reader of returned tuples must not withhold credit from an assertion on
the changed element.
