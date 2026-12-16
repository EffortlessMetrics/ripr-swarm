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

The changed `minor:` field stays `weakly_exposed`, as on main. The pin passes
on the old version and fails on the new one, so it is an honest pin, but
main's reading (the old `minor: k` through the new `let k = 2;`, giving 2)
refuses it, and #19190 keeps every refusal main gives: crediting it would
need a proof that the whole old version passes the test, and each proof
tried leaked a pin that fails on both versions (RIPR-SPEC-0225 decision 14).
This is the recorded missed credit of that decision.

## Must Not

- Credit a pin main's mixed reading refuses on the strength of the changed
  field's exact old value alone.
- Use mutation-runtime outcome vocabulary.
