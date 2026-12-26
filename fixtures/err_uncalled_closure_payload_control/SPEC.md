# Fixture: err_uncalled_closure_payload_control

Spec: RIPR-SPEC-0106

## Given

Issue #18694. `pay` stores a closure it never calls. The closure's split
`return Err(..)` changes its payload from `PayError::Code(7)` to
`PayError::Code(8)`. The owner's own exit for `amount > 1000` already builds
`PayError::Code(8)`, and the related test pins it:

```rust
assert_eq!(pay(2000), Err(PayError::Code(8)));
```

## When

```bash
cargo xtask fixtures err_uncalled_closure_payload_control
```

## Then

The changed value is built in the closure, not returned by `pay`, so the
owner's exit pin cannot witness it. The error-path finding has no owner sink
and reads `propagation_unknown`.

```expected-classes
probe:src_lib.rs:error_path:42f56271 -> propagation_unknown
```

## Must Not

- Credit the owner's exit pin for an error built in a closure or `async`
  block the owner only stores.
- Use mutation-runtime outcome vocabulary.
