# Fixture: python_helper_beside_dynamic_writer

Spec: RIPR-SPEC-0028

## Given

`pkg/names.py` stores `object.__setattr__` in a constant, as attrs does.
`test_reserved_name` calls `check`, and `check` calls the changed helper
`invalid_reason`.

## When

`cargo xtask fixtures python_helper_beside_dynamic_writer`

## Then

`test_reserved_name` is listed as a test that may reach the changed helper, so
the finding is `weakly_exposed`, not `no_static_path` (#21238). Naming
`__setattr__` does not show that the module replaces `invalid_reason`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:pkg_names.py:python_preview:e8e7735d -> weakly_exposed
```

## Must Not

- Read a file that spells a dynamic writer as proof that no test reaches its
  helpers.
- Credit the test's assertion for the changed helper: the relation is reach
  only.
