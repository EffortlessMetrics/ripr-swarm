# Fixture: err_else_if_arm_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #15274, `else if` chains. `check` ends in the tail chain
`if count > 9 { Err(OrderError::Huge(9)) } else if count > 3 { Err(OrderError::TooMany(1)) } else { Ok(count) }`,
and the diff changes the middle arm's payload to `TooMany(2)`. No `return`
builds `TooMany`; the other arms build `Huge` and `Ok(..)`.

The related test pins the whole owner result:

```rust
assert_eq!(check(4), Err(OrderError::TooMany(2)));
```

## When

```bash
cargo xtask fixtures err_else_if_arm_exact_pin
```

## Then

The changed arm is the owner's only source of `OrderError::TooMany`,
whichever condition holds, so the owner pin reads every arm of the chain
and credits the exact pin: both the `error_path` and the `return_value`
finding are `exposed`.

```expected-classes
probe:src_lib.rs:error_path:693e9f66 -> exposed
probe:src_lib.rs:return_value:af21f80f -> exposed
```

## Must Not

- Leave a changed `else if` error arm with an exact owner pin
  `weakly_exposed` (the reading before this change, `observation_unconfirmed`).
- Use mutation-runtime outcome vocabulary.
