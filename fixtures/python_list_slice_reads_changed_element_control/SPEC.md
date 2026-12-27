# Fixture: python_list_slice_reads_changed_element_control

Spec: RIPR-SPEC-0238

## Given

The same owner and edit as `python_list_slice_omits_changed_element_weakly_exposed`: the second element of the returned list changes from `b + 1` to `b + 2`. The test asserts `triple(1, 2, 3)[:2] == [1, 4]`. The slice reads the first two elements, so the test tells the old code from the new.

## When

`cargo xtask fixtures python_list_slice_reads_changed_element_control`

## Then

The finding keeps `exposed`: the changed element is among the elements the slice reads (#20312).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:d1644e2b -> exposed
```

## Must Not

Withhold credit from a changed list element when a literal slice in the assertion reads it.
