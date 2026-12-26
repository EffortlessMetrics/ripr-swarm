# Fixture: whole_value_earlier_let_old_only_let

Spec: RIPR-SPEC-0225

## Given

Production code replaces an earlier `let j = 1;` with `let k = 2;` plus
`let _unused = 0;`, and changes the constructor field from `minor: j + 1` to
`minor: k` in one diff. Three lines are added and two removed, so the diff
does not show the old owner exactly, and the old field line names `j`, a
binding only the old owner has:

```rust
pub fn version(major: u64, minor: u64, patch: u64) -> Version {
    let k = 2;
    let _unused = 0;
    Version { major, minor: k, patch }
}
```

The related test compares the whole result with `minor: 9`, a value neither
version returns (both return 2), so it fails on both versions:

```rust
assert_eq!(version(1, 2, 3), Version { major: 1, minor: 9, patch: 3 });
```

## When

```bash
ripr check --root fixtures/whole_value_earlier_let_old_only_let/input \
           --diff fixtures/whole_value_earlier_let_old_only_let/diff.patch --mode fast
```

## Then

`ripr` must NOT read the changed `minor:` field as `exposed`. Reading the old
field line through the new owner finds no `j`, so no mixed reading exists
either; the refusal must not depend on one. The new field line reads in the
closed subset and the old owner cannot be rebuilt, so the whole-value pin is
refused and the finding stays `weakly_exposed`.

## Must Not

- Credit a whole-value field pin because the old field line names a `let`
  the new owner lacks.
- Use mutation-runtime outcome vocabulary.
