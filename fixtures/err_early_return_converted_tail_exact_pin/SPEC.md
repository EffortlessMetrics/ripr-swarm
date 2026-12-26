# Fixture: err_early_return_converted_tail_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #15274, early error-variant pins. The diff adds a guard `return Err(AmountError::Negative(0));` before the tail
`text.parse().map_err(|_| AmountError::NotANumber)`.

The related test pins the whole owner result:

```rust
assert_eq!(parse_amount("-1"), Err(AmountError::Negative(0)));
```

## When

```bash
cargo xtask fixtures err_early_return_converted_tail_exact_pin
```

## Then

`map_err` returns `Ok(..)` or an `Err` holding the closure's value, so the tail
can build only `AmountError::NotANumber`. The guard is the owner's only source
of `AmountError::Negative`, and the exact pin observes it: the `error_path` and
the `return_value` finding are `exposed`. The guard's own `predicate` finding is
`exposed` with them (#5305): the pinned return ran, so the input made
`starts_with('-')` true.

```expected-classes
probe:src_lib.rs:predicate:e99cf1f0 -> exposed
probe:src_lib.rs:error_path:7a992e1d -> exposed
probe:src_lib.rs:return_value:396422e4 -> exposed
```

## Must Not

- Leave the new error return `weakly_exposed` and ask for the exact assertion
  the test already makes.
- Use mutation-runtime outcome vocabulary.
