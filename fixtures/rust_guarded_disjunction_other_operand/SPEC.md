# Fixture: rust_guarded_disjunction_other_operand

Spec: RIPR-SPEC-0001

Issue: #20206

## Given

Production code moves a boundary inside a disjunction from `>` to `>=`:

```rust
if member || price_cents > 10_000 {
```

to:

```rust
if member || price_cents >= 10_000 {
```

The only test pins `discounted(10_000, true) == 9_000`. The call sits on the
boundary value `10_000`, but with `member = true` the branch is taken under
both versions, so the comparison never decides the result and the call cannot
tell `>` from `>=`.

## When

```bash
cargo xtask fixtures rust_guarded_disjunction_other_operand
```

or:

```bash
ripr check --root fixtures/rust_guarded_disjunction_other_operand/input --diff fixtures/rust_guarded_disjunction_other_operand/diff.patch --mode fast
```

## Then

The changed predicate reads `infection_unknown`, and the reason names the
comparison `price_cents >= 10_000`, the guard `member = false` and the
boundary value, because no call of `discounted` holds that guard on the
boundary (#20206).

```expected-classes
probe:src_lib.rs:predicate:4c7dccab -> infection_unknown
```

## Must Not

- Credit the call `discounted(10_000, true)` as boundary evidence: another
  operand of the `||` already decides the condition.
- Report the boundary as an actionable missing discriminator.
