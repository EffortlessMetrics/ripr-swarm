# Fixture: err_tuple_payload_double_reference_iter_control

Spec: RIPR-SPEC-0197

## Given

Review 7474753880 on #17258. The owner takes `xs: &&[usize]` and loops
`for (idx, v) in xs.iter().enumerate()`. A workspace trait implements a
by-value `iter` for exactly that parameter type:

```rust
impl<'a, 'b> MyIter for &'a &'b [usize] { fn iter(self) -> It { .. } }
```

Method lookup finds that trait method in its first, by-value step, before
the deref to the slice's inherent `iter`, so `xs.iter()` returns the
workspace `It`, whose own `enumerate` yields `(Score, usize)` pairs; `Score`
has a capping `impl Add<usize>`. The diff changes
`return Err(CartError::Full(idx + 1));` to `+ 2`, and the related pin passes
on both versions:

```rust
assert_eq!(check(&&[3][..]), Err(CartError::Full(3)));
```

## When

```bash
cargo xtask fixtures err_tuple_payload_double_reference_iter_control
```

## Then

Only one shared `&[T]` or `&str`, or one `&mut [T]` with `iter_mut`, makes
the inherent std source the parameter's own by-value method. For a `&&[T]` the
index is not known to be `usize`, `idx + 1` may be the user `Add`, and both
findings stay `weakly_exposed`.

```expected-classes
probe:src_lib.rs:error_path:a8afa40c -> weakly_exposed
probe:src_lib.rs:return_value:ec378abc -> weakly_exposed
```

## Must Not

- Strip every reference layer before reading the receiver as a std slice.
- Use mutation-runtime outcome vocabulary.
