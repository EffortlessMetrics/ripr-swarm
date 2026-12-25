# Fixture: python_conftest_store_out_of_reach_control

Spec: RIPR-SPEC-0238

## Given

`tests/conftest.py` replaces `sqlite3.connect` with a logging wrapper in
`pytest_configure`. The changed function `kind` runs only code of its own
file, on the literals the test passes. The edit changes the text it looks
for.

## When

`cargo xtask fixtures python_conftest_store_out_of_reach_control`

## Then

The finding reads `exposed`, as it does without the conftest (#20401).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_utils.py:python_preview:bb957639 -> exposed
```

## Must Not

- Report `mocked_module` for a test whose only substitution is one the changed function cannot reach.
