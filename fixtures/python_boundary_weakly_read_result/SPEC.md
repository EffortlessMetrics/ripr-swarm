# Fixture: python_boundary_weakly_read_result

Spec: RIPR-SPEC-0028

## Given

`label(n)` returns `"big"` when `n > 5` and `"small"` otherwise. The edit changes the comparison to `n >= 5`. The test binds `label(5)`, checks only `result is not None`, and then asserts `label(9) == "big"`.

## When

`cargo xtask fixtures python_boundary_weakly_read_result`

## Then

The finding is `weakly_exposed` and names the boundary as the missing check: `label` returns a string on both branches, so the `None` check on the call at 5 passes whichever branch ran, and the exact assertion reads a call off the boundary (#20311). The test passes on both versions.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_label.py:python_preview:c4e07f6e -> weakly_exposed
```

## Must Not

Credit the change as `exposed` because the test mentions the result of the boundary call in a check that every result of `label` passes.
