# Fixture: python_raises_earlier_guard_weakly_exposed

Spec: RIPR-SPEC-0224

## Given

`total` raises `TypeError("Expected an int")` from an argument guard, then computes `scaled = result * 2`, changed to `result * 3`, and returns it. One test pins the guard with `pytest.raises(TypeError, match="Expected an int")`; the other only asserts `total(1, 2)` is truthy. Both tests pass on the old and the new code.

## When

`cargo xtask fixtures python_raises_earlier_guard_weakly_exposed`

## Then

The finding is `weakly_exposed`: nothing after the changed assignment can raise, so the exception assertion pins a raise that ended the call earlier and is not selected for this change (family-relevant selection item 1, #17974).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:8b05c305 -> weakly_exposed
```

## Must Not

Credit the changed assignment as `exposed` through the message pin on the earlier guard.
