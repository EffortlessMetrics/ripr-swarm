# Fixture: err_offset_payload_dependency_type_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, review repro on PR #17209. The same cart as
`err_offset_payload_overloaded_add_control`, but `Score` comes from a
dependency (`use scores::Score;`, `scores = "1"`), so no `impl Add` appears
in the workspace. `Cart::add` changes
`return Err(CartError::Full(Score(self.items.len()) + 1));` to `+ 2`. If the
dependency's `Add<usize>` caps its output at `3`, the related pin passes on
both versions:

```rust
assert_eq!(cart.add(4), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_offset_payload_dependency_type_control
```

## Then

The core `Score(self.items.len())` is a constructor of a type the workspace
does not declare, so the `+` may be an overload. The offset witness stays a
candidate and both findings stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:3eb53ad7 -> weakly_exposed
probe:src_lib.rs:return_value:3d8c1a7b -> weakly_exposed
```

## Must Not

- Complete the offset witness because the workspace text holds no `Add`
  (this fixture read `exposed` at 72b94f99).
- Use mutation-runtime outcome vocabulary.
