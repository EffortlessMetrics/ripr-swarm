# Fixture: rust_err_variant_field_whole_equality

Spec: RIPR-SPEC-0225

## Given

Issue #17428 (found in the `hex` crate's `val`). The owner returns early with
`return Err(DecodeError::InvalidChar { c: lower as char, index: idx + 1 });`,
the literal opening on the line before the changed initializer, and the diff
changes `index: idx + 1` to `index: idx + 2`. `DecodeError` derives
`PartialEq`. The related test compares the whole error value:

```rust
assert_eq!(
    check_pair(b"ag", 2).unwrap_err(),
    DecodeError::InvalidChar { c: 'g', index: 3 }
);
```

## When

```bash
cargo xtask fixtures rust_err_variant_field_whole_equality
```

## Then

`unwrap_err()` removes the owner's `Err`, the expected literal names the
same variant and pins `index` to `3`, and at `idx == 2` the old initializer
computes `3` and the new one `4`, so the derived equality fails for the
changed field (RIPR-SPEC-0225 decision 12) and the finding reads `exposed`.

```expected-classes
probe:src_lib.rs:field_construction:423989d5 -> weakly_exposed
```

History-sync join (#17712): the joined tree carries the public
oracle-identity rule, which withholds `exposed` here until the asserted
value's identity is resolved. The block records the joined reading; the
intended reading above is restored by #17712.

## Must Not

- Keep the `no field-value assertion observes the constructed field` gap
  for an exact equality on the whole variant value.
- Use mutation-runtime outcome vocabulary.
