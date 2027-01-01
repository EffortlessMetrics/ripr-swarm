# Fixture: err_tuple_payload_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #15274, early error-variant pins rule 6. `check` changes its early `return Err(OrderError::TooMany(1));` to
`return Err(OrderError::TooMany(2));`. `OrderError` is a workspace enum that
derives `PartialEq` and declares the tuple variant `TooMany(u32)`.

The related test pins the whole owner result:

```rust
assert_eq!(check(4), Err(OrderError::TooMany(2)));
```

## When

```bash
cargo xtask fixtures err_tuple_payload_exact_pin
```

## Then

The changed construction reaches its own error-variant sink: the tuple
payload `(2)` is the declared variant's argument list, not a call, so the
propagation witness completes and the owner pin credits both the
`error_path` and the `return_value` finding as `exposed`.

```expected-classes
probe:src_lib.rs:error_path:c14b295f -> exposed
probe:src_lib.rs:return_value:1259b8bb -> exposed
```

## Must Not

- Read the tuple payload's parentheses as a call (the pre-#15274 reading,
  which left this exact pin `weakly_exposed` with `propagate: weak`).
- Use mutation-runtime outcome vocabulary.
