# Fixture: python_any_repeated_import

Spec: RIPR-SPEC-0238

## Given

The value under `"a"` changes from `n` to `n * 3`. A second test imports the same `ANY` locally. Both tests pass on both versions.

## When

`cargo xtask fixtures python_any_repeated_import`

## Then

The changed return reads `weakly_exposed`. The module import still supplies the wildcard to `test_f`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b157d12b -> weakly_exposed
```

## Must Not

Give credit for a value the assertion accepts on both versions.
