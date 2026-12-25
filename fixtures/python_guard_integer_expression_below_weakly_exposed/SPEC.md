# Fixture: python_guard_integer_expression_below_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`unit` picks a size label through `if size < 1024:`, `elif size < 1024**2:`, `elif size < 1024**3:` and a final `else`. The edit changes the `else` return from `"GB"` to `"GiB"`. The parametrized test passes sizes `1`, `1024` and `1024 * 1024`. Each is below `1024**3`, so the test passes on the old and the new code.

## When

`cargo xtask fixtures python_guard_integer_expression_below_weakly_exposed`

## Then

The finding reads `weakly_exposed`: the bounds `1024**2` and `1024**3` and the row `1024 * 1024` are read as the integers they compute, and no observed input reaches the `else` arm (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:e389c3db -> weakly_exposed
```

## Must Not

Credit an edit in the `else` arm as `exposed` when every guard bound and every observed input is an integer literal or closed integer arithmetic over literals, and no input reaches that arm.
