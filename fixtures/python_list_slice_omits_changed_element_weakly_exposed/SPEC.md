# Fixture: python_list_slice_omits_changed_element_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

`triple(a, b, c)` returns `[a, b + 1, c]`. The edit changes the second element to `b + 2`. The test asserts `triple(1, 2, 3)[:1] == [1]`. The slice reads the first element only, so the test passes on the old and the new code.

## When

`cargo xtask fixtures python_list_slice_omits_changed_element_weakly_exposed`

## Then

The finding reads `weakly_exposed`: the literal slice is resolved to the elements it reads, and the changed element is not among them (#20312).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:d1644e2b -> weakly_exposed
```

## Must Not

Credit a changed list element as `exposed` through an equality on a literal slice that leaves that element out.
