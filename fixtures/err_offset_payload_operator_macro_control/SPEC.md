# Fixture: err_offset_payload_operator_macro_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, review repro on PR #17209. The same cart as
`err_offset_payload_overloaded_add_control`, but the capping overload is
written with the `impl_ops` macro, so the word `Add` never appears:

```rust
impl_op_ex!(+ |a: Score, b: usize| -> usize { (a.0 + b).min(3) });
```

`Cart::add` changes
`return Err(CartError::Full(Score(self.items.len()) + 1));` to `+ 2`, and the
related pin `assert_eq!(cart.add(4), Err(CartError::Full(3)))` passes on both
versions.

## When

```bash
cargo xtask fixtures err_offset_payload_operator_macro_control
```

## Then

The core `Score(self.items.len())` is a constructor, not a declared primitive
integer, so the offset witness stays a candidate and both findings stay
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:3eb53ad7 -> weakly_exposed
probe:src_lib.rs:return_value:3d8c1a7b -> weakly_exposed
```

## Must Not

- Complete the offset witness through an operator a macro may define (this
  fixture read `exposed` at 72b94f99).
- Use mutation-runtime outcome vocabulary.
