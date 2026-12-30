# Fixture: rust_deleted_arm_shared_variant_not_confirmed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0229
Issue: #20413

## Given

`by_int` matches on its argument. The arms for `1` and `2` both return `Unit::Byte`. The diff deletes the
`1 => Unit::Byte,` arm. The integration test asserts `by_int(2) == Unit::Byte`.

The authored crate compiles. Its one test passes on the old tree and on the new tree (`cargo test` on
both): the `2` arm still returns `Unit::Byte` once the `1` arm is gone.

## When

```bash
cargo xtask fixtures rust_deleted_arm_shared_variant_not_confirmed
```

## Then

The `match_arm` finding on the deleted arm reads `weakly_exposed`. A removed arm has no selector left to
compare the call with, and the variant it returned is still returned by another arm of the same function,
so the assertion naming that variant does not tell the two trees apart.

`rust_deleted_arm_own_variant_exposed` is the other half of the pair.

Expected classes (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:match_arm:b9a6a66c -> weakly_exposed
```

## Must Not

- Read the finding `exposed` because an assertion names a variant another arm still returns.
- Claim from static evidence that the test catches the change.
