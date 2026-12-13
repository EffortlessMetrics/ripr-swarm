# Fixture: whole_value_earlier_let_old_pin

Spec: RIPR-SPEC-0225

## Given

Production code changes an earlier `let` and the constructor field that reads
it in one diff (`let k = 5;` to `let k = 2;`, and `minor: k` to
`minor: k + 1`). The old version returns `minor` 5 and the new one 3:

```rust
pub fn version(major: u64, minor: u64, patch: u64) -> Version {
    let k = 2;
    Version { major, minor: k + 1, patch }
}
```

The related test compares the whole result with `minor: 5`, the old value:

```rust
assert_eq!(version(1, 2, 3), Version { major: 1, minor: 5, patch: 3 });
```

## When

```bash
ripr check --root fixtures/whole_value_earlier_let_old_pin/input \
           --diff fixtures/whole_value_earlier_let_old_pin/diff.patch --mode fast
```

## Then

The changed `minor:` field stays `exposed`: the pin passes on the old version
and fails on the new one. Reading the old `minor: k` through the new
`let k = 2;` gave 2, a value neither version returns, and refused the pin.

This is the should-stay-`exposed` control for #19190.

## Must Not

- Refuse a pin the old version computes because the old field line was read
  through a `let` the diff also changed.
- Use mutation-runtime outcome vocabulary.
