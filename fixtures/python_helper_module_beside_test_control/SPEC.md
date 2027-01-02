# Fixture: python_helper_module_beside_test_control

Spec: RIPR-SPEC-0238

## Given

`test/test_lib.py` checks the changed function with `assert_equal`, imported
by `from common import assert_equal`. `test` is not a package, so pytest
puts it on `sys.path` and `common` is `test/common.py`. The test fails on
the edit.

## When

`cargo xtask fixtures python_helper_module_beside_test_control`

## Then

The helper's `assert result == expected` is the test's oracle, and the
finding is `exposed` (#20477).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:lib.py:python_preview:021c601d -> exposed
```

## Must Not

- Report the call as an unclassified oracle.
