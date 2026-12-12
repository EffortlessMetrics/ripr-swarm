# Fixture: rust_method_own_doctest

Spec: RIPR-SPEC-0279

Owner: analysis-fixtures

Issue: #17427

## Given

The inherent method `Meters::doubled` changes `self.0 * 2` to `self.0 * 3`.
Its only test is its own runnable doc example in `src/lib.rs`, which imports
the type from the library (`use method_doctest::Meters;`), binds
`let m = Meters(2);` and asserts `assert_eq!(m.doubled(), 4);`. `cargo test`
runs that example as its own crate, and it fails on the change.

## When

`cargo xtask fixtures rust_method_own_doctest` runs the public diff analyzer.

## Then

The doc example relates to `Meters::doubled` as `direct_owner_call` and reach
reads `yes`. The finding is not the actionable `no_static_path`. Whether the
assertion discriminates the change stays the existing oracle rules' decision.

## Must Not

- Read `no_static_path` or reach `no` for a method whose own runnable doc
  example calls it on a value of its type.
