# Fixture: rust_variant_field_pattern_sole_builder_credited

Spec: RIPR-SPEC-0225

## Given

Issue #17873, the credited twin of
`rust_variant_field_pattern_renamed_builder_control`. `make` builds
`DecodeError::InvalidChar { c, index: idx + 2 }` (from `idx + 1`) in an early
`return`, and no other production code builds that variant under any name.
The related test passes a digit and pins the changed field:

```rust
assert!(matches!(make('5', 2), Err(DecodeError::InvalidChar { c: '5', index: 4 })));
```

## When

The exact diff is analyzed.

## Then

The owner's literal is the only source of the variant, so a matching pattern
read the changed field. The `field_construction` finding reads `exposed`.

```expected-classes
probe:src_lib.rs:error_path:8b238431 -> weakly_exposed
probe:src_lib.rs:field_construction:8ac4df82 -> exposed
probe:src_lib.rs:return_value:4de80eb2 -> weakly_exposed
```

## Must Not

- Withhold the pattern credit when no production code renames or rebuilds
  the variant.
- Use mutation-runtime outcome vocabulary.

Refs #17873.
