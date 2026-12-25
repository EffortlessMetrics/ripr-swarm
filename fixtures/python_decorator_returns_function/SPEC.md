# Fixture: python_decorator_returns_function

Spec: RIPR-SPEC-0028

## Given

`pass_environment` in `templates/marks.py` sets an attribute on the function and
returns it. The changed function `join` is imported with that decorator, and
`test_join` pins its exact result.

## When

`cargo xtask fixtures python_decorator_returns_function`

## Then

The decorator changes no call, so the finding is `exposed`, not `static_unknown`
with `decorator_indirection` (#21266).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:templates_filters.py:python_preview:6ce2ce43 -> exposed
```

## Must Not

- Read any other decorator of the project as transparent
  (`python_decorator_wraps_in_registry`).
