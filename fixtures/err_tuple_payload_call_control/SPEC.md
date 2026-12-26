# Fixture: err_tuple_payload_call_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, early error-variant pins rule 6. `check` changes its early
`return Err(OrderError::TooMany(limit_code(count + 1)));` to
`return Err(OrderError::TooMany(limit_code(count)));`. `OrderError` is a
workspace enum that derives `PartialEq` and declares the tuple variant
`TooMany(u32)`, but the payload is a call. The related test pins the whole
owner result:

```rust
assert_eq!(check(4), Err(OrderError::TooMany(2)));
```

## When

```bash
cargo xtask fixtures err_tuple_payload_call_control
```

## Then

The tuple-payload witness admits only a call-free argument list. A call in
the payload may not carry the changed value, so propagation stays `weak` and
both findings stay `weakly_exposed` even though the assertion is exact.

```expected-classes
probe:src_lib.rs:error_path:f95dc346 -> weakly_exposed
probe:src_lib.rs:return_value:e3b1b388 -> weakly_exposed
```

## Must Not

- Complete the error-variant witness through a payload that calls.
- Use mutation-runtime outcome vocabulary.
