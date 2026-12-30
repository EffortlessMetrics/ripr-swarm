# Fixture: err_tail_if_arm_same_variant_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, the control for `err_tail_if_arm_exact_pin`. The changed arm
is the same `Err(OrderError::TooMany(2))`, but the other arm builds the same
variant, `Err(OrderError::TooMany(count))`. The related test has the same exact
value and takes the other arm:

```rust
assert_eq!(check(2), Err(OrderError::TooMany(2)));
```

## When

```bash
cargo xtask fixtures err_tail_if_arm_same_variant_control
```

## Then

Both arms build `TooMany`, so the variant alone does not show which arm ran:
`check(2)` returns `TooMany(2)` from the other arm on both versions. The
owner pin refuses the tail `if` and both findings stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:693e9f66 -> weakly_exposed
probe:src_lib.rs:return_value:af21f80f -> weakly_exposed
```

## Must Not

- Credit the variant pin when another exit can build the same variant.
- Use mutation-runtime outcome vocabulary.
