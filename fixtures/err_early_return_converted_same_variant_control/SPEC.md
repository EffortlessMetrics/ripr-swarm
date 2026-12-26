# Fixture: err_early_return_converted_same_variant_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, early error-variant pins. The diff adds a guard `return Err(AmountError::Negative(0));` before the tail
`text.parse().map_err(|_| AmountError::Negative(0))`. The test passes on both
versions.

The related test pins the whole owner result:

```rust
assert_eq!(parse_amount("-1"), Err(AmountError::Negative(0)));
```

## When

```bash
cargo xtask fixtures err_early_return_converted_same_variant_control
```

## Then

The tail converts its error into the changed variant, so the pinned value may
have come from the tail. The error-variant pin refuses and both findings stay
`weakly_exposed`.

```expected-classes
probe:src_lib.rs:predicate:e99cf1f0 -> infection_unknown
probe:src_lib.rs:error_path:7a992e1d -> weakly_exposed
probe:src_lib.rs:return_value:396422e4 -> weakly_exposed
```

## Must Not

- Credit the pin because the tail ends in `map_err`: the converted variant must
  be another one.
- Use mutation-runtime outcome vocabulary.
