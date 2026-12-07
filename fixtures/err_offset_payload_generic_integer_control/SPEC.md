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
primitive integer and both findings stay `weakly_exposed`. In this shape the
observation stage also stays unconfirmed, so the fixture holds the class
with or without the owner-scope check; the unit test
`a_rebound_integer_or_collection_name_refuses_its_term` pins the integer
refusal itself.

```expected-classes
probe:src_lib.rs:error_path:e9542824 -> weakly_exposed
probe:src_lib.rs:return_value:83dd6c83 -> weakly_exposed
```

## Must Not

- Read a generic parameter named like a primitive integer as that integer.
- Use mutation-runtime outcome vocabulary.
