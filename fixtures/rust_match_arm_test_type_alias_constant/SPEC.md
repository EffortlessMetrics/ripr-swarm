# Fixture: rust_match_arm_test_type_alias_constant

Spec: RIPR-SPEC-0229

## Given

`src/lib.rs` changes the `Kind::Beta` arm of `weight` from `2` to `5`. The
integration test `tests/t.rs` declares `type Kind = Other;` and gives
`Other` an associated `const Beta: app::Kind = app::Kind::Alpha`, then asserts
`weight(&Kind::Beta) == 1` (#20056).

## When

```bash
cargo xtask fixtures rust_match_arm_test_type_alias_constant
```

## Then

The test's `Kind::Beta` is the test file's constant, which is `Alpha`, so the
test never selects the changed arm and passes on both versions. A related
test file that declares its own `Kind`, or renames an import to it, makes an
input qualified by `Kind` unreadable for arm selection, so the arm reads
`weakly_exposed`, not `exposed`.

## Must Not

- Credit the changed arm as exposed through the test-side constant.
