# Fixture: err_tuple_payload_integer_parameter_exact_pin

Spec: RIPR-SPEC-0197

## Given

Issue #17227, the positive beside its controls. `check(n: usize)` changes
`return Err(CartError::Full(n + 1));` to `+ 2`, and the related test pins the
whole owner result on an input that takes the guard:

```rust
assert_eq!(check(3), Err(CartError::Full(5)));
```

## When

```bash
cargo xtask fixtures err_tuple_payload_integer_parameter_exact_pin
```

## Then

`n` is a `usize` parameter the body does not rebind, so `n + 2` is built-in
arithmetic, the payload moves, and the pin observes it. Both findings read
`exposed`.

```expected-classes
probe:src_lib.rs:error_path:44c4c7db -> exposed
probe:src_lib.rs:return_value:03bdea45 -> exposed
```

## Must Not

- Withhold the witness from an operator payload whose operands are declared
  primitive integers.
- Use mutation-runtime outcome vocabulary.
