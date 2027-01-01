# Fixture: rust_variant_field_pattern_macro_unrelated_credited

Spec: RIPR-SPEC-0225

## Given

Issue #18242, the credited twin of
`rust_variant_field_pattern_macro_built_control`. The same
`bad!` macro (`DecodeError::$v { .. }`) exists, but production code invokes it
only as `bad!(Empty)`, never with the changed variant. `make` builds
`DecodeError::InvalidChar { c, index: idx + 2 }` (from `idx + 1`) and no
other production code builds `InvalidChar`. The related test passes a digit
and pins the changed field:

```rust
assert!(matches!(make('5', 2), Err(DecodeError::InvalidChar { c: '5', index: 4 })));
```

## When

The exact diff is analyzed.

## Then

The owner's literal is the only source of `InvalidChar`, so a matching
pattern read the changed field. The `field_construction` finding reads
`exposed`.

```expected-classes
probe:src_lib.rs:error_path:8b238431 -> weakly_exposed
probe:src_lib.rs:field_construction:8ac4df82 -> exposed
probe:src_lib.rs:return_value:4de80eb2 -> weakly_exposed
```

## Must Not

- Withhold the pattern credit because a macro exists that could build other
  variants.
- Use mutation-runtime outcome vocabulary.

Refs #18242.
