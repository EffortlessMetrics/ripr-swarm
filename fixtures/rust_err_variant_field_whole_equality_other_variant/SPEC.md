# Fixture: rust_err_variant_field_whole_equality_other_variant

Spec: RIPR-SPEC-0225

## Given

The negative control for #17428. The owner is the one in
`rust_err_variant_field_whole_equality`, and `DecodeError` gains a second
variant `OddLength { index: usize }`. The diff changes `index: idx + 1` to
`index: idx + 2` inside `DecodeError::InvalidChar { .. }`. The related test
compares the owner's error with the other variant, which merely shares the
field name:

```rust
assert_eq!(
    check_pair(b"ag", 2).unwrap_err(),
    DecodeError::OddLength { index: 3 }
);
```

## When

```bash
cargo xtask fixtures rust_err_variant_field_whole_equality_other_variant
```

## Then

The expected literal names a variant other than the one the owner builds,
so it pins no constructed field (RIPR-SPEC-0225 decision 12) and the
finding stays `weakly_exposed` with the missing field-value discriminator.

```expected-classes
probe:src_lib.rs:field_construction:423989d5 -> weakly_exposed
```

## Must Not

- Credit `index: 3` written in another variant as observing the
  `InvalidChar` field.
- Use mutation-runtime outcome vocabulary.
