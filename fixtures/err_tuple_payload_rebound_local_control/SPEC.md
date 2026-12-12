# Fixture: err_tuple_payload_rebound_local_control

Spec: RIPR-SPEC-0197

## Given

Issue #17227 (review row P7 on #17209). `check(n: usize)` rebinds
`let n = Score(n);` before the guard, where `Score` has a capping
`impl Add<usize>`. The diff changes `return Err(CartError::Full(n + 1));` to
`+ 2`, and the related pin passes on both versions:

```rust
assert_eq!(check(3), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_tuple_payload_rebound_local_control
```

## Then

The body rebinds `n`, so the parameter's `usize` no longer types the operand.
The call-free payload does not complete the error witness and both findings
stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:44c4c7db -> weakly_exposed
probe:src_lib.rs:return_value:03bdea45 -> weakly_exposed
```

## Must Not

- Read a rebound name with its parameter's type (this fixture read `exposed`
  on main 1ce8a542).
- Use mutation-runtime outcome vocabulary.
