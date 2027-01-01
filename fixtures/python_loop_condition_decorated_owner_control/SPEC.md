# Fixture: python_loop_condition_decorated_owner_control

Spec: RIPR-SPEC-0260

## Given

`tally` walks `xs` with `for x in xs: if x >= 10:` (edited from `if x > 10:`) and carries the decorator `@keep`, which appends it to the list `KEPT`. One test asserts `tally([15, 3]) == 1`, which both conditions answer alike. A second test calls every function in `KEPT` with `[10]` and never names `tally`; it fails on the old condition.

## When

`cargo xtask fixtures python_loop_condition_decorated_owner_control`

## Then

The finding stays `exposed`: a decorator may keep the owner for a caller that never names it, so the read calls need not be every input (#23715).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:cdfd911a -> exposed
```

## Must Not

Lower a changed loop condition in a decorated owner to `weakly_exposed` from the elements of its direct calls alone.
