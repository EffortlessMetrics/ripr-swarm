# Fixture: err_offset_payload_generic_integer_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, review repro P1 on PR #17209. `Cart::add` declares a generic
parameter named `u32` bounded by `Add<usize, Output = usize>` and changes
`return Err(CartError::Full(n + 1));` to `+ 2` for `n: u32`. The test passes
`&Score(3)`, whose `Add` caps at `3`, so the related pin passes on both
versions:

```rust
assert_eq!(cart.add(&Score(3)), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_offset_payload_generic_integer_control
```

## Then

The generic parameter rebinds `u32` in the owner's scope, so `n` is not a
primitive integer: neither the offset reading nor the call-free payload
reading (#17227) completes the error witness, propagation stays weak, and
both findings stay `weakly_exposed`. The observation stage also stays
unconfirmed in this shape.

```expected-classes
probe:src_lib.rs:error_path:e9542824 -> weakly_exposed
probe:src_lib.rs:return_value:83dd6c83 -> weakly_exposed
```

## Must Not

- Read a generic parameter named like a primitive integer as that integer.
- Use mutation-runtime outcome vocabulary.
