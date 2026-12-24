# Fixture: err_tuple_payload_type_alias_control

Spec: RIPR-SPEC-0197

## Given

Issue #17227 (review rows P6 on #17209). `check(n: Count)` takes
`type Count = Score;`, where the workspace `Score` has a capping
`impl Add<usize>` (`(self.0 + extra).min(3)`). The diff changes
`return Err(CartError::Full(n + 1));` to `+ 2`, and the related pin passes on
both versions:

```rust
assert_eq!(check(Score(3)), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_tuple_payload_type_alias_control
```

## Then

`Count` is not a primitive integer, so `n + 1` may be the user `Add`. The
call-free payload does not complete the error witness and both findings stay
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:44c4c7db -> weakly_exposed
probe:src_lib.rs:return_value:03bdea45 -> weakly_exposed
```

## Must Not

- Complete the witness for an operator payload whose operand type may
  overload the operator (this fixture read `exposed` on main 1ce8a542).
- Use mutation-runtime outcome vocabulary.
