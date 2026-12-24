# Fixture: python_guard_arithmetic_constant_below_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

The module binds `KB = 1024`, `MB = 1024**2` and `GB = 1024**3` once each. `unit` picks a size label through `if size < KB:`, `elif size < MB:`, `elif size < GB:` and a final `else`. The edit changes the `else` return from `"GB"` to `"GiB"`. The parametrized test passes sizes `1`, `1024` and `1024 * 1024`. Each is below `GB`, so the test passes on the old and the new code.

## When

`cargo xtask fixtures python_guard_arithmetic_constant_below_weakly_exposed`

## Then

The finding reads `weakly_exposed`: `MB` and `GB` are read as the integers their bindings compute, and no observed input reaches the `else` arm (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:e389c3db -> weakly_exposed
```

## Must Not

Credit an edit in the `else` arm as `exposed` when every guard bound is a module constant bound once to an integer literal or to closed integer arithmetic over literals, and no observed input reaches that arm.
