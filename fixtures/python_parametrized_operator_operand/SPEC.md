# Fixture: python_parametrized_operator_operand

Spec: RIPR-SPEC-0201

## Given

`Duration.__add__` calls the module helper `fquotmod`. The only test adds two
objects that a parametrize table builds: `ADD_CASES`, an annotated module list,
holds `Duration(3)` and `Duration(4)` under the argnames `left` and `right`.

## When

`cargo xtask fixtures python_parametrized_operator_operand`

## Then

`test_add` is listed as a test that may reach `fquotmod` through
`Duration.__add__`, so the finding is `weakly_exposed`, not `no_static_path`
(#21231).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_isodate_duration.py:python_preview:89853dda -> weakly_exposed
```

## Must Not

- Credit the test's assertion for the changed helper: the relation is reach
  only, and the finding is never `exposed`.
