# Fixture: rust_deleted_arm_own_variant_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0229
Issue: #20413

## Given

`by_int` matches on its argument. Only the arm for `1` returns `Unit::Byte`. The diff deletes that arm. The
integration test asserts `by_int(1) == Unit::Byte`.

The authored crate compiles. Its one test passes on the old tree and fails on the new tree (`cargo test`
on both): without the arm, `by_int(1)` returns `Unit::Mega`.

## When

```bash
cargo xtask fixtures rust_deleted_arm_own_variant_exposed
```

## Then

The `match_arm` finding on the deleted arm reads `exposed`. No other arm or return site of the function
yields `Unit::Byte`, so the assertion naming it keeps the established reading.

`rust_deleted_arm_shared_variant_not_confirmed` is the other half of the pair.

Expected classes (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:match_arm:b9a6a66c -> exposed
```

## Must Not

- Lose the reading because the shared-variant rule fires on a variant no other site returns.
- Claim from static evidence that the test catches the change.
