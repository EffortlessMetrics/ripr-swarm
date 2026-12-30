# Fixture: err_else_if_final_arm_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #15274, `else if` chains. `check` ends in
`if count > 9 { Ok(9) } else if count > 3 { Ok(count) } else { Err(OrderError::TooFew(1)) }`,
and the diff changes the final `else` arm's payload to `TooFew(2)`.

The related test pins the whole owner result:

```rust
assert_eq!(check(1), Err(OrderError::TooFew(2)));
```

## When

```bash
cargo xtask fixtures err_else_if_final_arm_exact_pin
```

## Then

Every other arm is an `Ok(..)` exit, so the changed final arm is the only
source of `TooFew` and the exact pin makes both findings `exposed`.

```expected-classes
probe:src_lib.rs:error_path:7cb89859 -> exposed
probe:src_lib.rs:return_value:78ecf659 -> exposed
```

## Must Not

- Read only the first two arms of an `else if` chain.
- Use mutation-runtime outcome vocabulary.
