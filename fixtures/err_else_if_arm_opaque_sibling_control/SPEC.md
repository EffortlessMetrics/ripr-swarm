# Fixture: err_else_if_arm_opaque_sibling_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, the control for `err_else_if_arm_exact_pin`. The first arm
returns `Err(huge())`, where `huge()` builds `OrderError::TooMany(2)`, and the
diff changes the middle arm from `TooMany(1)` to `TooMany(2)`. The related
test takes the first arm:

```rust
assert_eq!(check(12), Err(OrderError::TooMany(2)));
```

## When

```bash
cargo xtask fixtures err_else_if_arm_opaque_sibling_control
```

## Then

`Err(huge())` may hold any variant, and this pin passes on both versions
through it. The owner pin refuses the chain and both findings stay
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:693e9f66 -> weakly_exposed
probe:src_lib.rs:return_value:af21f80f -> weakly_exposed
```

## Must Not

- Read an opaque `Err(f())` arm as unable to build the changed variant.
- Use mutation-runtime outcome vocabulary.
