# Fixture: python_ignore_collect_hook_skips_test_file

Spec: RIPR-SPEC-0238

## Given

`tests/conftest.py` holds a `pytest_ignore_collect` hook that skips a file
whose name has a `_py<digit>` marker for another Python version. The only
test is in `tests/test_shipping_py2.py`, which pytest skips on Python 3.

## When

`cargo xtask fixtures python_ignore_collect_hook_skips_test_file`

## Then

The finding is `static_unknown` with `test_activation_unresolved`, and its
next step names the hook, not an ignore list (#20476).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:shipping.py:python_preview:32401d93 -> static_unknown
```

## Must Not

- Credit the test in the skipped file.
- Advise writing the ignore list as string literals when the conftest has none.
