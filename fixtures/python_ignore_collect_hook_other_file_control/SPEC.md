# Fixture: python_ignore_collect_hook_other_file_control

Spec: RIPR-SPEC-0238

## Given

`tests/conftest.py` holds a `pytest_ignore_collect` hook that skips a file
whose name has a `_py<digit>` marker for another Python version.
`tests/test_shipping.py` has no marker, so pytest collects it, and its test
fails on the edit.

## When

`cargo xtask fixtures python_ignore_collect_hook_other_file_control`

## Then

The finding is `exposed`, as it is without the hook (#20476).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:shipping.py:python_preview:32401d93 -> exposed
```

## Must Not

- Report `test_activation_unresolved` for a file the hook cannot select.
