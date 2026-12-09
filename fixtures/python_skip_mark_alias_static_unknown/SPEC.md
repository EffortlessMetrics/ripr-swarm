# Fixture: python_skip_mark_alias_static_unknown

Spec: RIPR-SPEC-0238

## Given

`price` changes `return n * 3` to `return n * 4`. The only test asserts `price(2) == 6` under `@requires_tool`, a module-level name bound to `pytest.mark.skipif(shutil.which("no-such-tool-xyz") is None, ...)`. Pytest skips the test, on the old and the new code.

## When

`cargo xtask fixtures python_skip_mark_alias_static_unknown`

## Then

The finding is `static_unknown` with `decorator_indirection`: the named mark controls the test the way the inline `@pytest.mark.skipif(...)` does, and its condition is not evaluated (rule 24, #17963).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> static_unknown
```

## Must Not

Credit the change as `exposed` through a test whose skip mark is spelled through a name.
