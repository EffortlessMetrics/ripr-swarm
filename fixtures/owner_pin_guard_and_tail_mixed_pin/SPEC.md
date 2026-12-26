# Fixture: owner_pin_guard_and_tail_mixed_pin

Spec: RIPR-SPEC-0197

## Given

Production code changes a guard's condition and the owner's `Ok` tail in one
diff (`if a > 5` to `if a > 20`, and `Ok(a + 1)` to `Ok(a - 1)`):

```rust
pub fn owner(a: u32) -> Result<u32, u32> {
    if a > 20 {
        return Err(1);
    }
    Ok(a - 1)
}
```

At `owner(9)` the old owner takes the guard and returns `Err(1)`; the new owner
returns `Ok(8)`. The related test pins `Ok(10)`, a value neither version
returns, so it fails on both versions:

```rust
assert_eq!(owner(9), Ok(10));
```

## When

```bash
ripr check --root fixtures/owner_pin_guard_and_tail_mixed_pin/input \
           --diff fixtures/owner_pin_guard_and_tail_mixed_pin/diff.patch --mode fast
```

## Then

`ripr` must NOT read the changed `Ok(a - 1)` tail as `exposed`. Reading the old
tail `Ok(a + 1)` through the new guard `a > 20` gave `Ok(10)`, the pinned value,
so the pin looked like it matched the old version. The old owner reads through
its own guard and returns `Err(1)`, so the finding stays `weakly_exposed`.

## Must Not

- Read the old tail through a guard the diff also changed.
- Use mutation-runtime outcome vocabulary.
