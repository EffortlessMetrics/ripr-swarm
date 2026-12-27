# Fixture: python_conftest_local_import_store_out_of_reach_control

Spec: RIPR-SPEC-0238

## Given

The `pytest_configure` hook of `tests/conftest.py` imports `sqlite3` in its
own body and replaces `sqlite3.connect` in a chained assignment. The changed
function calls nothing, and its test fails on the edit.

## When

`cargo xtask fixtures
python_conftest_local_import_store_out_of_reach_control`

## Then

The finding is `exposed`, because the changed function cannot reach
`sqlite3.connect` (#20401, #21099).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:shipping.py:python_preview:32401d93 -> exposed
```

## Must Not

- Withhold credit for a store the changed function cannot reach.
