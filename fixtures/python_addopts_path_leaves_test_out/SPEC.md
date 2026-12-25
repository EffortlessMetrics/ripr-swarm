# Fixture: python_addopts_path_leaves_test_out

Spec: RIPR-SPEC-0238

## Given

`pytest.ini` holds `addopts = -q smoke`, so a plain `pytest` run collects
only `smoke/`. The exact test of `double` is in `tests/test_calc.py`. The
edit changes the factor.

## When

`cargo xtask fixtures python_addopts_path_leaves_test_out`

## Then

The finding reads `static_unknown`: the only related test is outside every
path that `addopts` names (#20399).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_calc.py:python_preview:3d03e5e1 -> static_unknown
```

## Must Not

- Credit a test that a plain `pytest` run never collects.
