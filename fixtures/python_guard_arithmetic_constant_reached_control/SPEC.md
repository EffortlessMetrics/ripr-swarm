# Fixture: python_guard_arithmetic_constant_reached_control

Spec: RIPR-SPEC-0260

## Given

The same owner as `python_guard_arithmetic_constant_below_weakly_exposed`: the edit changes the `else` return of `unit` from `"GB"` to `"GiB"`. The parametrized test adds a row `(1024**3, "GiB")`. That size is not below `GB`, so the row runs the `else` arm and tells the old code from the new.

## When

`cargo xtask fixtures python_guard_arithmetic_constant_reached_control`

## Then

The finding keeps `exposed`: a strong related call passes an input that reaches the `else` arm (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:e389c3db -> exposed
```

## Must Not

Withhold credit from an edit in the `else` arm when an observed input reaches it past a module constant bound to closed integer arithmetic.
