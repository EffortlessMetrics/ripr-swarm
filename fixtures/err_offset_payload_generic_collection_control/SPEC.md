# Fixture: err_offset_payload_generic_collection_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, review repro P4 on PR #17209. `Cart::add` declares a generic
parameter named `Vec` and changes
`return Err(CartError::Full(n.len() + 1));` to `+ 2` for `n: &Vec`. The
bound's `len()` returns a `Score` whose workspace `Add<usize>` caps at `3`,
so the related pin passes on both versions:

```rust
assert_eq!(cart.add(&Rows), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_offset_payload_generic_collection_control
```

## Then

The generic parameter rebinds `Vec` in the owner's scope, so `n.len()` is
not a standard collection length. The offset witness stays a candidate and
both findings stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:347e980a -> weakly_exposed
probe:src_lib.rs:return_value:96700e7b -> weakly_exposed
```

## Must Not

- Read a generic parameter named like a std collection as that collection
  (this fixture read `exposed` at d6fda048 and with the owner-scope check
  removed).
- Use mutation-runtime outcome vocabulary.
