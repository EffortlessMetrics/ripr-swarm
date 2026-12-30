# Fixture: python_expected_any_local_import_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

`cfg` changes `"size": n * 3` to `"size": n * 4` in its returned dict. The only test imports `unittest.mock.ANY` inside the test function and asserts `cfg(2) == {"size": ANY, "unit": ANY}`. The test passes on the old and the new code.

## When

`cargo xtask fixtures python_expected_any_local_import_weakly_exposed`

## Then

The finding is `weakly_exposed`: an expected side whose every value is `ANY` reached through an import local to the test fixes the dict keys but no value, so the equality is a weak relational check (rule 1, #17967).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:211c0d51 -> weakly_exposed
```

## Must Not

Grade an equality against a side made only of `ANY` as an exact value and credit the change as `exposed`, wherever in the test file the wildcard import sits.
