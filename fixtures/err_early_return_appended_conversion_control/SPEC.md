# Fixture: err_early_return_appended_conversion_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, early error-variant pins. The diff adds a guard
`return Err(AmountError::Negative(0));` and also appends
`.map_err(|_| AmountError::NotANumber)` to a tail that already ends in
`.map_err(|_| AmountError::Negative(0))`. No line is removed, and the test
passes on both versions.

The related test pins the whole owner result:

```rust
assert_eq!(parse_amount("-1"), Err(AmountError::Negative(0)));
```

## When

```bash
cargo xtask fixtures err_early_return_appended_conversion_control
```

## Then

The new tail builds only `AmountError::NotANumber`, but the old one built the
pinned error at the test's input. The diff touches the tail's lines, so the
conversion is not read and the error-variant pin refuses.

```expected-classes
probe:src_lib.rs:predicate:e99cf1f0 -> infection_unknown
probe:src_lib.rs:error_path:7a992e1d -> weakly_exposed
probe:src_lib.rs:return_value:396422e4 -> weakly_exposed
probe:src_lib.rs:error_path:d16c7ff6 -> weakly_exposed
probe:src_lib.rs:return_value:f2753287 -> weakly_exposed
```

## Must Not

- Read a conversion the diff itself adds as proof of what the old owner built.
- Use mutation-runtime outcome vocabulary.
