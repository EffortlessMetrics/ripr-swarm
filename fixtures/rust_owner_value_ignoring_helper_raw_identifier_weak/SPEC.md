# Fixture: rust_owner_value_ignoring_helper_raw_identifier_weak

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #17276

## Given

`over` changes its returned comparison from `qty > 10` to `qty >= 10`; the
two versions disagree only at `qty == 10`. The test passes `over(10)` to the test-module helper `ignore`, spelled `r#ignore` at the call. The helper never reads its argument.

The authored crate compiles. Its one test passes on both sides of the diff (`cargo test` on the old and
the new tree), so the test cannot tell the two apart.

## When

```bash
cargo xtask fixtures rust_owner_value_ignoring_helper_raw_identifier_weak
```

## Then

The `predicate` finding reads `weakly_exposed`, and its discriminate summary
says the test discards or masks the call's value. The assertion is exact, but
it observes the helper's constant, not `over`'s result.

`rust_owner_value_ignoring_helper_deferred_local_exposed` is the other half of the pair.

## Must Not

- Read `exposed` from an exact assertion on a value the helper computes
  without the owner's result.
- Advise a repair that keeps the ignoring helper around the owner call.
