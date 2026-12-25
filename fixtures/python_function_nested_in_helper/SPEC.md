# Fixture: python_function_nested_in_helper

Spec: RIPR-SPEC-0028

## Given

The changed function `is_skipped` is defined inside `_platforms`, which calls
it. The only test calls `ios_platforms`, which calls `_platforms`.

## When

`cargo xtask fixtures python_function_nested_in_helper`

## Then

`test_skips_unreleased_versions` is listed as a test that may reach
`is_skipped`, so the finding is `weakly_exposed`, not `no_static_path` (#21240).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:pkg_platforms.py:python_preview:96dea13f -> weakly_exposed
```

## Must Not

- Credit the test's assertion for the nested function: the relation is reach
  only.
