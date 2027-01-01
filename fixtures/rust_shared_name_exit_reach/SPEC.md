# Fixture: rust_shared_name_exit_reach

Spec: RIPR-SPEC-0094

## Given

Two owners change an early `return u64::MAX;` to `return u64::MAX - 1;`.
Each test asserts against `u64::MAX` on an input that leaves through another
exit, one directly and one through the wrapper `clip`:

```rust
assert_eq!(scaled(2), u64::MAX);
assert_eq!(clip(2), u64::MAX);
```

`cargo test` passes on both versions.

## When

```bash
cargo xtask fixtures rust_shared_name_exit_reach
```

or:

```bash
ripr check --root fixtures/rust_shared_name_exit_reach/input \
           --diff fixtures/rust_shared_name_exit_reach/diff.patch --mode fast
```

## Then

`ripr` MUST NOT report either changed return as `exposed`: sharing the name
`MAX` with the changed line does not show the call ran it (#23808).

## Must Not

- Raise either `return_value` row to `exposed`.
- Use mutation-runtime outcome vocabulary reserved for real mutation execution.
