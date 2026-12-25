# Fixture: python_guard_str_affix_present_control

Spec: RIPR-SPEC-0260

## Given

The same owner as `python_guard_str_affix_absent_weakly_exposed`: the edit changes the return under `if path.endswith((".py", ".pyi")):` from `"python"` to `"Python"`. The test asserts `language("setup.py") == "Python"`. That path ends in `.py`, so the call enters the arm and tells the old code from the new.

## When

`cargo xtask fixtures python_guard_str_affix_present_control`

## Then

The finding keeps `exposed`: a strong related call passes an input with the suffix (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:5ded541a -> exposed
```

## Must Not

Withhold credit from an edit under `if NAME.endswith(<string literals>):` when an observed input has one of the suffixes.
