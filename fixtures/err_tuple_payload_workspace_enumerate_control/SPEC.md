# Fixture: err_tuple_payload_workspace_enumerate_control

Spec: RIPR-SPEC-0197

## Given

Review 7471503529 on #17258. The workspace type `Coll` declares its own
`enumerate()`, which yields `(Score, usize)` pairs, and `Score` has a capping
`impl Add<usize>` (`(self.0 + extra).min(3)`). The owner loops
`for (idx, v) in xs.enumerate()` and the diff changes
`return Err(CartError::Full(idx + 1));` to `+ 2`. The related pin passes on
both versions:

```rust
assert_eq!(check(&Coll(vec![3])), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_tuple_payload_workspace_enumerate_control
```

## Then

`xs.enumerate()` is called on a workspace `Coll`, not through an inherent
`str` or slice source, so `idx` is not known to be `usize` and `idx + 1` may be the user `Add`. The
call-free payload does not complete the error witness and both findings stay
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:a8afa40c -> weakly_exposed
probe:src_lib.rs:return_value:ec378abc -> weakly_exposed
```

## Must Not

- Credit a loop index as an integer because the method that bound it is
  named `enumerate`.
- Use mutation-runtime outcome vocabulary.
