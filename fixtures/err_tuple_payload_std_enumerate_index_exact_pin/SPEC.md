# Fixture: err_tuple_payload_std_enumerate_index_exact_pin

Spec: RIPR-SPEC-0197

## Given

Review 7470766768 on #17258. The owner loops
`for (idx, v) in xs.iter().enumerate()` over `&[usize]`, and the diff changes
`return Err(CartError::Full(idx + 1));` to `+ 2`. `xs.iter()` is the
inherent slice method on a `&[usize]` parameter. The related pin takes the first slot:

```rust
assert_eq!(check(&[3]), Err(CartError::Full(2)));
```

## When

```bash
cargo xtask fixtures err_tuple_payload_std_enumerate_index_exact_pin
```

## Then

A std slice iterator's `enumerate` is `Iterator::enumerate`, which yields
`usize`, so `idx + 1` is primitive integer
arithmetic: the call-free payload completes the error witness and the exact
pin (old `Full(1)`, new `Full(2)`) makes both findings `exposed`.

```expected-classes
probe:src_lib.rs:error_path:a8afa40c -> exposed
probe:src_lib.rs:return_value:ec378abc -> exposed
```

## Must Not

- Leave a std `enumerate()` index without integer evidence (the first head
  of #17258 moved the verdict-corpus row `config-missing-equals-line` to a
  gap this way).
- Use mutation-runtime outcome vocabulary.
