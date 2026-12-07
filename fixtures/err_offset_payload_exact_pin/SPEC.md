# Fixture: err_offset_payload_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #15274, early error-variant pins rule 6. `Cart::add` changes its early
`return Err(CartError::Full(self.items.len() + 1));` to
`return Err(CartError::Full(self.items.len()));`. The payload calls `len()`,
but the diff changes only the trailing `+ 1`, the payload's outermost
operation.

The related test pins the whole owner result:

```rust
assert_eq!(cart.add(4), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_offset_payload_exact_pin
```

## Then

Every evaluation of the unchanged core `self.items.len()` moves the payload
by the removed offset, so no call can drop the change. The propagation
witness completes and both findings are `exposed`.

```expected-classes
probe:src_lib.rs:error_path:78138985 -> exposed
probe:src_lib.rs:return_value:91b7e063 -> exposed
```

## Must Not

- Refuse the witness because the unchanged core holds a call (the
  pre-#15274 reading, `propagate: weak`).
- Use mutation-runtime outcome vocabulary.
