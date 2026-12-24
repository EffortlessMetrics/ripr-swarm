# Fixture: whole_value_earlier_let_mixed_pin

Spec: RIPR-SPEC-0225

## Given

Production code changes an earlier `let` and the constructor field that reads
it in one diff (`let k = 1;` to `let k = 2;`, and `minor: k + 1` to
`minor: k`). Both versions return `minor` 2:

```rust
pub fn version(major: u64, minor: u64, patch: u64) -> Version {
    let k = 2;
    Version { major, minor: k, patch }
}
```

The related test compares the whole result with `minor: 3`, a value neither
version returns, so it fails on both versions:

```rust
assert_eq!(version(1, 2, 3), Version { major: 1, minor: 3, patch: 3 });
```

## When

```bash
ripr check --root fixtures/whole_value_earlier_let_mixed_pin/input \
           --diff fixtures/whole_value_earlier_let_mixed_pin/diff.patch --mode fast
```

## Then

`ripr` must NOT read the changed `minor:` field as `exposed`. Reading the old
`minor: k + 1` through the new `let k = 2;` gave 3, the pinned value, so the
pin looked like it matched the old version. The old version reads through its
own `let k = 1;` and returns 2, so the finding stays `weakly_exposed`.

This is the should-stay-`weakly_exposed` control for #19190; its twin
`whole_value_earlier_let_old_pin` stays `exposed`.

## Must Not

- Read the old field line through a `let` the diff also changed.
- Use mutation-runtime outcome vocabulary.
