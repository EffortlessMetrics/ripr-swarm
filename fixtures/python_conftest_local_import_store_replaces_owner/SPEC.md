# Fixture: python_conftest_local_import_store_replaces_owner

Spec: RIPR-SPEC-0238

## Given

The `pytest_configure` hook of `tests/conftest.py` imports `shipping` in its
own body and replaces `shipping.shipping` in a tuple assignment. The test
passes before and after the edit, because it calls the replacement.

## When

`cargo xtask fixtures python_conftest_local_import_store_replaces_owner`

## Then

The finding is `static_unknown` with `mocked_module`, and the limit names
the line of the conftest (#21099).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:shipping.py:python_preview:32401d93 -> static_unknown
```

## Must Not

- Read `exposed` from a test that calls the replacement.
