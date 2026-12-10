# Fixture: rust_variant_field_pattern_renamed_builder_control

Spec: RIPR-SPEC-0225

## Given

Issue #17873. `make` builds `DecodeError::InvalidChar { c, index: idx + 2 }`
(from `idx + 1`) in an early `return` that only a digit input reaches. Its
other path returns `fallback()`, which builds the same variant under a
renamed import:

```rust
use DecodeError::InvalidChar as Bad;
Bad { c: 'g', index: 3 }
```

The related test passes a letter, so it never reaches the changed literal:

```rust
assert!(matches!(make('g', 2), Err(DecodeError::InvalidChar { c: 'g', index: 3 })));
```

That test passes on the code before and after the diff.

## When

The exact diff is analyzed.

## Then

The rename counts as one more production source of the variant, so the
pattern does not show which literal it matched. The `field_construction`
finding reads `weakly_exposed`. This is a static reading of the source, not
a run of the test.

```expected-classes
probe:src_lib.rs:error_path:8b238431 -> weakly_exposed
probe:src_lib.rs:field_construction:8ac4df82 -> weakly_exposed
probe:src_lib.rs:return_value:4de80eb2 -> weakly_exposed
```

## Must Not

- Read the owner's literal as the only source of a variant that production
  code also builds under a renamed import.
- Use mutation-runtime outcome vocabulary.

Refs #17873.
