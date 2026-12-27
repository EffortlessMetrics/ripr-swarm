# Fixture: python_expected_any_named_constant_control

Spec: RIPR-SPEC-0238

## Given

`cfg` changes `"size": n * 3` to `"size": n * 4` in its returned dict. The test file defines `class Size(enum.IntEnum)` with a member `ANY = 6` and asserts `cfg(2)["size"] == Size.ANY`. The file never imports `unittest.mock`. The test passes on the old code and fails on the new code.

## When

`cargo xtask fixtures python_expected_any_named_constant_control`

## Then

The finding stays `exposed`: `Size.ANY` is an enum member that pins the value 6, not the mock wildcard, so the equality keeps the exact reading (rule 1, #17967).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:211c0d51 -> exposed
```

## Must Not

Read a name or attribute spelled `ANY` as `unittest.mock.ANY` when no import binds it to the mock module.
