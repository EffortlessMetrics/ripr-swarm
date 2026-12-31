# Fixture: rust_guarded_tail_same_value_pin

Spec: RIPR-SPEC-0197

## Given

Two owners return `None` above a limit and a changed product below it
(`Some(n * 2)` to `Some(n * 3)`, `Some(n * 4)` to `Some(n * 5)`). Each test
pins its owner at zero, where both versions return `Some(0)`:

```rust
assert_eq!(bump(0), Some(0));
assert_eq!(lift(0).unwrap(), 0);
```

`cargo test` passes on both versions of each owner.

## When

```bash
cargo xtask fixtures rust_guarded_tail_same_value_pin
```

or:

```bash
ripr check --root fixtures/rust_guarded_tail_same_value_pin/input \
           --diff fixtures/rust_guarded_tail_same_value_pin/diff.patch --mode fast
```

## Then

`ripr` MUST NOT report either changed return as `exposed`: the early
`return None;` is the same in both versions, so equal tail payloads at the
pinned input mean equal owner values there (#20528).

## Must Not

- Raise either `return_value` row to `exposed`.
- Use mutation-runtime outcome vocabulary reserved for real mutation execution.
