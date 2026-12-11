# Fixture: invisible_change_bound_multiplier_input

Spec: RIPR-SPEC-0197

## Given

The diff changes the literal factor in two integer products from two to three.
One integration test calls `scale_units` on each input in a table of zeroes.
Another calls `scale_fee` with the result of a helper that returns zero.

## When

The exact diff is analyzed.

## Then

Both return-value findings are `weakly_exposed`. The table fixes every input
at zero, so its tested products agree. The helper's result is unread by the
static input fold, so the report says the test has no established separating
input. Both integration tests pass against both versions.

```expected-classes
probe:src_lib.rs:return_value:a9afd9ea -> weakly_exposed
probe:src_lib.rs:return_value:ecb4fd42 -> weakly_exposed
```

## Must Not

- Credit either test as exposing the changed factor.
- Report that the helper's result is established to be zero.
