# Fixture: err_offset_payload_method_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, the control for `err_offset_payload_exact_pin`. The diff
removes the same `+ 1`, but inside a receiver: `(self.items.len() + 1).min(9)`
becomes `(self.items.len()).min(9)`. The related test is the same exact pin:

```rust
assert_eq!(cart.add(4), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_offset_payload_method_control
```

## Then

The offset is not the payload's outermost operation: `min` may clamp both
versions to the same value. The witness stays a candidate and both findings
stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:12a31d32 -> weakly_exposed
probe:src_lib.rs:return_value:bc9115f5 -> weakly_exposed
```

## Must Not

- Complete the witness for a change a method call may absorb.
- Use mutation-runtime outcome vocabulary.
