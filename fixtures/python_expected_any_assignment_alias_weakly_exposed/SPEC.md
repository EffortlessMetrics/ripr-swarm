# Fixture: python_expected_any_assignment_alias_weakly_exposed

Spec: RIPR-SPEC-0238

## Given

`cfg` changes `"size": n * 3` to `"size": n * 4` in its returned dict. The
test file binds `anything = mock.ANY` at module level and asserts
`cfg(2) == {"size": anything, "unit": anything}`. The test passes on the old
code and on the new code.

## When

`cargo xtask fixtures python_expected_any_assignment_alias_weakly_exposed`

## Then

The finding is `weakly_exposed`: `anything` is bound to `unittest.mock.ANY`
by a module-level assignment alias, so the expected side fixes the dict keys
but no value and the equality is a weak relational check (rule 1, #17967).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:211c0d51 -> weakly_exposed
```

## Must Not

Credit the change as `exposed` because the wildcard is aliased by assignment
rather than by import.
