# Fixture: error_type_argument_not_a_variant

Spec: RIPR-SPEC-0106

## Given

The changed line returns `Err(Error::Empty)` for an empty input. The only tests
pass a non-empty input and name the error type without comparing a variant:

```rust
assert_eq!(level("abc"), Ok::<u64, Error>(3));
assert_eq!(level("abc").unwrap(), (3, Error::Empty).0);
```

## When

```bash
cargo xtask fixtures error_type_argument_not_a_variant
```

or:

```bash
ripr check --root fixtures/error_type_argument_not_a_variant/input \
           --diff fixtures/error_type_argument_not_a_variant/diff.patch --mode fast
```

## Then

`ripr` MUST NOT report the changed return as `exposed`: a type argument and a
discarded tuple element compare nothing, and an `Ok(..)` expected value cannot
observe which `Err` variant was returned (#21698).

## Must Not

- Raise the `error_path` or `return_value` row to `exposed`.
- Use mutation-runtime outcome vocabulary reserved for real mutation execution.
