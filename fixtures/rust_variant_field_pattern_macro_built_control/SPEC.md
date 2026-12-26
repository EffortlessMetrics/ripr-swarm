# Fixture: rust_variant_field_pattern_macro_built_control

Spec: RIPR-SPEC-0225

## Given

Issue #18242. `make` builds `DecodeError::InvalidChar { c, index: idx + 2 }`
(from `idx + 1`) in an early `return` that only a digit input reaches. Its
other path returns `fallback()`, which builds the same variant through a
macro that takes the variant name as an `ident`:

```rust
macro_rules! bad {
    ($v:ident) => { DecodeError::$v { c: 'g', index: 3 } };
}
bad!(InvalidChar)
```

The related test passes a letter, so it never reaches the changed literal:

```rust
assert!(matches!(make('g', 2), Err(DecodeError::InvalidChar { c: 'g', index: 3 })));
```

That test passes on the code before and after the diff.

## When

The exact diff is analyzed.

## Then

The macro call counts as one more production source of the variant, so the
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
  code also builds through a macro taking the variant name.
- Use mutation-runtime outcome vocabulary.

Refs #18242.
