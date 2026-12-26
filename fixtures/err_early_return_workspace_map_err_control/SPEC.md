# Fixture: err_early_return_workspace_map_err_control

Spec: RIPR-SPEC-0197

## Given

Issue #15274, early error-variant pins. The workspace type `Digits` declares its own `map_err`, which ignores its
argument and returns `Err(AmountError::Negative(0))`. The diff adds a guard
`return Err(AmountError::Negative(0));` before the tail
`Digits(text).map_err(|_| AmountError::NotANumber)`. The test passes on both
versions.

The related test pins the whole owner result:

```rust
assert_eq!(parse_amount("-1"), Err(AmountError::Negative(0)));
```

## When

```bash
cargo xtask fixtures err_early_return_workspace_map_err_control
```

## Then

A workspace `map_err` may return any error, so the tail is not known to build
only `AmountError::NotANumber`. Both findings stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:predicate:e99cf1f0 -> infection_unknown
probe:src_lib.rs:error_path:7a992e1d -> weakly_exposed
probe:src_lib.rs:return_value:396422e4 -> weakly_exposed
```

## Must Not

- Read a method as `Result::map_err` by its name. The receiver must be a
  standard `Result` by construction, such as `text.parse()` on a `&str`
  parameter.
- Use mutation-runtime outcome vocabulary.
