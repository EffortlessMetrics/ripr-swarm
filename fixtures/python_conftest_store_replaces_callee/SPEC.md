# Fixture: python_conftest_store_replaces_callee

Spec: RIPR-SPEC-0238

## Given

`tests/conftest.py` replaces `utils.norm`, which the changed function `kind`
calls, with a function that always returns `INT INX`. The edit changes the
text `kind` looks for.

## When

`cargo xtask fixtures python_conftest_store_replaces_callee`

## Then

The finding reads `static_unknown` with `mocked_module`, and the limit names
the line of the conftest that replaces `utils.norm` (#20401).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_utils.py:python_preview:bb957639 -> static_unknown
```

## Must Not

- Credit a test that runs with a replaced callee of the changed function.
