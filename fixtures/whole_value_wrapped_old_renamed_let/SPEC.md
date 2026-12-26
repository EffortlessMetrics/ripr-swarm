# Fixture: whole_value_wrapped_old_renamed_let

Spec: RIPR-SPEC-0225

## Given

Production code renames an earlier `let k = 1;` to `let j = 3;` and replaces a
wrapped field initializer (`minor: k` over `+ 4,`) with `minor: j + 2,` plus a
comment line. Both blocks are even, so the diff shows the old owner, but the
old field line `minor: k` is only the first line of the old initializer:

```rust
pub fn version(major: u64, minor: u64, patch: u64) -> Version {
    let j = 3;
    Version {
        major,
        minor: j + 2,
        // note
        patch,
    }
}
```

The related test compares the whole result with `minor: 1`, the value of the
old first line alone. Both versions return 5, so the test fails on both:

```rust
assert_eq!(version(1, 2, 3), Version { major: 1, minor: 1, patch: 3 });
```

## When

```bash
ripr check --root fixtures/whole_value_wrapped_old_renamed_let/input \
           --diff fixtures/whole_value_wrapped_old_renamed_let/diff.patch --mode fast
```

## Then

`ripr` must NOT read the changed `minor:` field as `exposed`. The rebuilt old
field line does not hold the whole old initializer, and reading the old line
through the new owner finds no `k`, so no reading of the old value exists;
the whole-value pin is refused and the finding stays `weakly_exposed`.

## Must Not

- Credit a whole-value field pin because the old initializer was wrapped and
  its first line names a `let` the new owner lacks.
- Use mutation-runtime outcome vocabulary.
