# Fixture: python_method_run_on_a_built_object

Spec: RIPR-SPEC-0201

## Given

`cached` builds a `Cached`, whose `info` calls the changed method
`Cached._used`. The test decorates a function with `cached` and checks
`double.info()`. It never names `Cached`.

## When

`cargo xtask fixtures python_method_run_on_a_built_object`

## Then

`test_info_counts_one_value_per_key` is listed as a test that may reach
`Cached._used`, so the finding is `static_unknown`, not `no_static_path`
(#22647).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:pkg_caching.py:python_preview:1c72950e -> static_unknown
```

## Must Not

- Relate a test that uses nothing of the module that builds a `Cached`.
- Credit the test's assertion for the changed method: the relation is reach
  only.
