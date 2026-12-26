# Fixture: err_else_if_arm_same_variant_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, the control for `err_else_if_arm_exact_pin`. The first arm
builds the same variant with the new payload, `Err(OrderError::TooMany(2))`
for `count > 9`, and the diff changes the middle arm from `TooMany(1)` to
`TooMany(2)`. The related test takes the first arm:

```rust
assert_eq!(check(12), Err(OrderError::TooMany(2)));
```

## When

```bash
cargo xtask fixtures err_else_if_arm_same_variant_control
```

## Then

Two arms build `TooMany`, and this pin passes on both versions through the
unchanged first arm. The owner pin refuses the chain and both findings stay
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:693e9f66 -> weakly_exposed
probe:src_lib.rs:return_value:af21f80f -> weakly_exposed
```

## Must Not

- Credit the variant pin when another arm of the chain can build the same
  variant.
- Use mutation-runtime outcome vocabulary.
