# Fixture: rust_changed_guard_no_call_separates

Spec: RIPR-SPEC-0001

Issue: #20206

## Given

One edit changes both operands of a condition, the guard and the boundary:

```rust
if !member && price_cents > 10_000 {
```

to:

```rust
if member && price_cents >= 10_000 {
```

The only test binds `let member = false;` and pins
`discounted(10_000, member) == 10_000`. The call sits on the boundary value
`10_000`, but the condition is false under both versions: before the edit
because `10_000 > 10_000` is false, after it because `member` is false. The
test passes on both versions.

## When

```bash
cargo xtask fixtures rust_changed_guard_no_call_separates
```

or:

```bash
ripr check --root fixtures/rust_changed_guard_no_call_separates/input --diff fixtures/rust_changed_guard_no_call_separates/diff.patch --mode fast
```

## Then

The changed predicate reads `infection_unknown`, and the reason names both
conditions, because every call of `discounted` gets the same result from each
(#20206).

```expected-classes
probe:src_lib.rs:predicate:5f5ef6cd -> infection_unknown
```

## Must Not

- Credit the call `discounted(10_000, member)` as boundary evidence: the
  comparison alone would change at `10_000`, the whole condition does not.
- Report the boundary as an actionable missing discriminator.
