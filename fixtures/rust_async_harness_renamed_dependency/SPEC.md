# Fixture: rust_async_harness_renamed_dependency

Spec: RIPR-SPEC-0197

## Given

An `async fn` owner changes its predicate from `>=` to `>`. A test under
`#[tokio::test]` awaits it at the boundary input and asserts the exact value,
and the package's manifest binds the name `tokio` to another package
(`package = "faketokio"`).

## When

`cargo xtask fixtures rust_async_harness_renamed_dependency` analyzes the
fixture.

## Then

The one finding is `static_unknown`, and its evidence names the attribute and
the package the manifest binds `tokio` to. The same source under a plain
`tokio` dependency reads `exposed`
(`async_harness_credit_needs_the_manifest_to_keep_the_crate_name` in
`crates/ripr/tests/owner_pin_execution.rs`).

## Must Not

- Credit the assertion because the attribute is spelled `tokio::test`
- Report a missing test or a weak oracle for a harness ripr could not establish
