# Fixture: err_else_if_arm_ok_input_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, the control for `err_else_if_arm_exact_pin`. Same owner and
edit; the related test takes the `Ok` arm:

```rust
assert_eq!(check(2), Ok(2));
```

## When

```bash
cargo xtask fixtures err_else_if_arm_ok_input_control
```

## Then

The pin never reaches the changed arm and passes on both versions, so both
findings stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:693e9f66 -> weakly_exposed
probe:src_lib.rs:return_value:af21f80f -> weakly_exposed
```

## Must Not

- Credit an exact owner pin whose input takes another arm of the chain.
- Use mutation-runtime outcome vocabulary.
