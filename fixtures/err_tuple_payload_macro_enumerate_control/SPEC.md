# Fixture: err_tuple_payload_macro_enumerate_control

Spec: RIPR-SPEC-0197

## Given

Review 7472701422 on #17258. `Coll::iter()` returns the workspace type `It`,
whose own `enumerate` yields `(Score, usize)` pairs; `Score` has a capping
`impl Add<usize>` (`(self.0 + extra).min(3)`). `It` declares that method through
a `macro_rules!` item expanded as `pairs_method!(enumerate);`, so no `fn enumerate` text appears. The owner loops `for (idx, v) in xs.iter().enumerate()` and the diff
changes `return Err(CartError::Full(idx + 1));` to `+ 2`. The related pin
passes on both versions:

```rust
assert_eq!(check(&Coll(vec![3])), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_tuple_payload_macro_enumerate_control
```

## Then

`xs` is a workspace `Coll`, not a `&str` or `&[T]` parameter, so `xs.iter()` is
not known to be the inherent std slice method and the loop index is not known
to be `usize`; `idx + 1` may be the user `Add`. The call-free payload does not
complete the error witness and both findings stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:a8afa40c -> weakly_exposed
probe:src_lib.rs:return_value:ec378abc -> weakly_exposed
```

## Must Not

- Read a workspace `enumerate` as `Iterator::enumerate`, however it is
  declared.
- Use mutation-runtime outcome vocabulary.
