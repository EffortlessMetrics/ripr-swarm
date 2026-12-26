# Fixture: err_one_line_tail_if_payload_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #17305. `check` ends in a tail `if` written on one source line:
`if count > 50 { Err(OrderError::TooMany(1)) } else { Ok(count) }`. The diff
changes only the error payload on that line, to `Err(OrderError::TooMany(2))`.

The related test pins the whole owner result:

```rust
assert_eq!(check(60), Err(OrderError::TooMany(2)));
```

The old owner returns `Err(OrderError::TooMany(1))` for `60`, so the test
tells the two versions apart.

## When

```bash
cargo xtask fixtures err_one_line_tail_if_payload_exact_pin
```

## Then

The edit stays inside the one `Err(..)` payload of the owner's only changed
line, so the error-variant pin holds and the exact pin is credited: the
changed `error_path` and `return_value` findings read `exposed`.

```expected-classes
probe:src_lib.rs:error_path:693e9f66 -> exposed
probe:src_lib.rs:return_value:af21f80f -> exposed
```

## Must Not

- Refuse a one-line pin whose only edit is the error payload.
- Use mutation-runtime outcome vocabulary.
