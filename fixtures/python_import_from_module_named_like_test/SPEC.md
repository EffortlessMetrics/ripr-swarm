# Fixture: python_import_from_module_named_like_test

Spec: RIPR-SPEC-0028

## Given

`tests/names_end_in_test_test.py` calls `main`, imported by `from
pkg.names_end_in_test import main`. That module is named like a test file
and defines its own `main`. The changed `main` is the one in `pkg/alpha.py`,
which no test runs.

## When

`cargo xtask fixtures python_import_from_module_named_like_test`

## Then

The two tests are not related to the changed function, and the finding is
`no_static_path` (#20405).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:pkg_alpha.py:python_preview:a4b27578 -> no_static_path
```

## Must Not

- List a test of `pkg/names_end_in_test.py` as a test of `pkg/alpha.py`.
