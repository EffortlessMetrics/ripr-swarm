# Fixture: python_decorator_wraps_in_registry

Spec: RIPR-SPEC-0028

## Given

The same function and test as `python_decorator_returns_function`, but
`pass_environment` returns a function of its own that never calls `join`. The test
passes before and after the edit.

## When

`cargo xtask fixtures python_decorator_wraps_in_registry`

## Then

The finding is `static_unknown` with `decorator_indirection` (#21266).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:templates_filters.py:python_preview:6ce2ce43 -> static_unknown
```

## Must Not

- Credit `test_join`: it never runs the changed line.
