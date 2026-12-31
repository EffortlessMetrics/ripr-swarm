# Fixture: match_arm_result_changed_in_macro_control

Spec: RIPR-SPEC-0229

## Given

Issue #21775. The test enters the changed arm, but an operand of `dbg!`
overwrites the result before the assertion reads it:

```rust
let got = rate(None);
dbg!(got.set(2));
assert_eq!(got, Cell::new(2));
```

## When

```bash
cargo xtask fixtures match_arm_result_changed_in_macro_control
```

## Then

The test passes on both versions, so the finding stays `weakly_exposed`.

```expected-classes
probe:src_lib.rs:match_arm:cc334b2f -> weakly_exposed
```

## Must Not

- Credit an assertion on a local that a macro operand may have changed.
- Use mutation-runtime outcome vocabulary.
