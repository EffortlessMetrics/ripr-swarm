# Fixture: python_helper_module_same_name_elsewhere

Spec: RIPR-SPEC-0238

## Given

`test/test_lib.py` checks the changed function with `assert_equal`, imported
by `from common import assert_equal`. Both `test/common.py` and
`tools/common.py` can be the top-level module `common`, and whichever a test
session imports first serves both.

## When

`cargo xtask fixtures python_helper_module_same_name_elsewhere`

## Then

The helper call stays an unclassified oracle, and the finding is
`static_unknown` (#20477).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:lib.py:python_preview:021c601d -> static_unknown
```

## Must Not

- Credit the assertion of one of the two modules.
