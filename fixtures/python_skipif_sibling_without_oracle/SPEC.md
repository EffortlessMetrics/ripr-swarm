# Fixture: python_skipif_sibling_without_oracle

Spec: RIPR-SPEC-0238

## Given

`compile_path` changes the separator it writes. No test calls it directly: both tests reach it only through the helper `make_route`, so neither lends an oracle. One of them, `test_route_on_posix`, carries `@pytest.mark.skipif(sys.platform == "win32", ...)`.

## When

`cargo xtask fixtures python_skipif_sibling_without_oracle`

## Then

The finding keeps the reading of the active tests (`weakly_exposed`), with no `test_activation_unresolved` limit. If the skipped test ran, it would be one more helper link with no oracle, so whether it runs cannot change the reading (#17646, #21212 cause 9: starlette `compile_path`).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:1fe25b3e -> weakly_exposed
```

## Must Not

- Read `static_unknown` because of a controlled test that could not lend an oracle even if it ran.
- Read `exposed`: no test observes the changed value.
