# Fixture: err_tail_if_arm_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #15274, early error-variant pins. `check` ends in the tail
`if count > 3 { Err(OrderError::TooMany(1)) } else { Ok(count) }`, and the
diff changes the payload to `TooMany(2)`. No `return` builds `TooMany`, and
the other arm builds `Ok(..)`.

The related test pins the whole owner result:

```rust
assert_eq!(check(4), Err(OrderError::TooMany(2)));
```

## When

```bash
cargo xtask fixtures err_tail_if_arm_exact_pin
```

## Then

The changed arm is the owner's only source of `OrderError::TooMany`, as an
early `return Err(..)` beside `Ok(..)` exits is. The owner pin reads the
tail `if`/`else` arms and credits the exact pin, so both the `error_path` and
the `return_value` finding are `exposed`.

```expected-classes
probe:src_lib.rs:error_path:693e9f66 -> exposed
probe:src_lib.rs:return_value:af21f80f -> exposed
```

## Must Not

- Leave a changed tail-`if` error arm with an exact owner pin `weakly_exposed`
  (the pre-#15274 reading, `observation_unconfirmed`).
- Use mutation-runtime outcome vocabulary.
