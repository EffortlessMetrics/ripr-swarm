# Fixture: python_addopts_test_path_control

Spec: RIPR-SPEC-0238

## Given

`pytest.ini` holds `addopts = --strict-markers --maxfail 1 tests/`, and
`tests/test_calc.py` checks `double(4)` with an exact value. The edit
changes the factor.

## When

`cargo xtask fixtures python_addopts_test_path_control`

## Then

The finding reads `exposed`: pytest starts collection in `tests/`, which
holds the test (#20399).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_calc.py:python_preview:3d03e5e1 -> exposed
```

## Must Not

- Report that the pytest configuration cannot be evaluated because `addopts` names a directory.
- Read `1`, the value of `--maxfail`, as a path.
