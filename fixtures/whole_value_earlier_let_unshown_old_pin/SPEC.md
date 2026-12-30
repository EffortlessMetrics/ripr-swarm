# Fixture: whole_value_earlier_let_unshown_old_pin

Spec: RIPR-SPEC-0225

## Given

Production code changes an earlier `let`, adds a second `let`, and changes the
constructor field that reads it in one diff (`let k = 1;` to `let k = 2;` plus
`let _unused = 0;`, and `minor: k + 1` to `minor: k`). Three lines are added
and two removed, so the diff does not show the old owner exactly:

```rust
pub fn version(major: u64, minor: u64, patch: u64) -> Version {
    let k = 2;
    let _unused = 0;
    Version { major, minor: k, patch }
}
```

The related test compares the whole result with `minor: 9`, a value neither
version returns, so it fails on both versions:

```rust
assert_eq!(version(1, 2, 3), Version { major: 1, minor: 9, patch: 3 });
```

## When

```bash
ripr check --root fixtures/whole_value_earlier_let_unshown_old_pin/input \
           --diff fixtures/whole_value_earlier_let_unshown_old_pin/diff.patch --mode fast
```

## Then

`ripr` must NOT read the changed `minor:` field as `exposed`. The old owner
cannot be rebuilt from the diff, so the closed reading that refuses a pin
neither version computes cannot be formed; the whole-value pin is refused
rather than credited and the finding stays `weakly_exposed`.

## Must Not

- Credit a whole-value field pin when the diff changes owner lines above the
  field line and does not show their old text.
- Use mutation-runtime outcome vocabulary.
