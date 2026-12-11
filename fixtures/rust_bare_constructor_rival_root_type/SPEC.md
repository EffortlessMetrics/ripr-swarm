# Fixture: rust_bare_constructor_rival_root_type

Spec: RIPR-SPEC-0005

Owner: analysis-fixtures

Issue: #18930

## Given

`src/a.rs` and `src/b.rs` each declare `pub struct Wrap(pub u32)` with an inherent `doubled`. The diff changes `a::Wrap::doubled` from `self.0 * 2` to `self.0 + 2`. The only test is in `src/b.rs` under `use super::*;` and asserts `assert_eq!(Wrap(4).doubled(), 12);`, which calls `b::Wrap::doubled` and passes on both versions.

## When

`cargo xtask fixtures rust_bare_constructor_rival_root_type` runs the public diff producer.

## Then

The return-value finding reads `reachable_unrevealed`: the test is related by a name match only, because the bare `Wrap(..)` head is the test file's own root type (#18930).

## Must Not

- Relate the test to `a::Wrap::doubled` as a direct owner call from a bare constructor head that names the test file's own type.
