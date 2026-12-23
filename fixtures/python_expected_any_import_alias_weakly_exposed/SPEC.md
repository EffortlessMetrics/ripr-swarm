# Fixture: python_expected_any_import_alias_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

`cfg` changes `"size": n * 3` to `"size": n * 4` in its returned dict. The test file has `from unittest.mock import ANY as A` and asserts `cfg(2) == {"size": A, "unit": A}`. The test passes on the old code and on the new code.

## When

`cargo xtask fixtures python_expected_any_import_alias_weakly_exposed`

## Then

The finding is `weakly_exposed`: `A` is bound to `unittest.mock.ANY` by a module-level import, so the expected side fixes the dict keys but no value and the equality is a weak relational check (rule 1, #17967).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:211c0d51 -> weakly_exposed
```

## Must Not

Credit the change as `exposed` because the wildcard is imported under another name.
