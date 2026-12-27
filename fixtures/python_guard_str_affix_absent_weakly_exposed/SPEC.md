# Fixture: python_guard_str_affix_absent_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`language` returns under `if path.endswith((".py", ".pyi")):`, then under `if path.startswith("docs/"):`, then falls through. The edit changes the first return from `"python"` to `"Python"`. The test asserts `language("docs/intro.md") == "text"` and `language("build.rs") == "other"`. Neither path ends in `.py` or `.pyi`, so the test passes on the old and the new code.

## When

`cargo xtask fixtures python_guard_str_affix_absent_weakly_exposed`

## Then

The finding reads `weakly_exposed` with missing input `path.endswith((".py", ".pyi"))`: the call is read as the builtin `str` method on the literal each call binds, and no observed input satisfies it (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:5ded541a -> weakly_exposed
```

## Must Not

Credit an edit under `if NAME.endswith(<string literals>):` as `exposed` when every strong related call binds `NAME` to a plain string literal without that suffix.
