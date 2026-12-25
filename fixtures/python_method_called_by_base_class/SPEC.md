# Fixture: python_method_called_by_base_class

Spec: RIPR-SPEC-0201

## Given

`Option.__init__` calls `super().__init__`, and `Parameter.__init__` calls
`self._parse_decls`. The changed method is `Option._parse_decls`. The test
builds an `Option`.

## When

`cargo xtask fixtures python_method_called_by_base_class`

## Then

`test_long_name` is listed as a test that may reach `Option._parse_decls`, so
the finding is `weakly_exposed`, not `no_static_path` (#21252).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:pkg_params.py:python_preview:b0f48ecf -> weakly_exposed
```

## Must Not

- Relate a test that builds only the base class.
- Credit the test's assertion for the changed method: the relation is reach
  only.
