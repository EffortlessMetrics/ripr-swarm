# Fixture: rust_bare_constructor_reexported_owner_type

Spec: RIPR-SPEC-0005

Owner: analysis-fixtures

Issue: #18930

## Given

`src/a.rs` declares `pub struct Wrap(pub u32)` with an inherent `doubled`, changed from `self.0 * 2` to `self.0 + 2`. `src/b.rs` declares no type and re-exports it (`pub use crate::a::*;`); its test under `use super::*;` asserts `assert_eq!(Wrap(4).doubled(), 6);`, which fails on the old code.

## When

`cargo xtask fixtures rust_bare_constructor_reexported_owner_type` runs the public diff producer.

## Then

The return-value finding reads `exposed`: the bare `Wrap(..)` head is the owner's type. Control for `rust_bare_constructor_rival_root_type`.

## Must Not

- Withhold the direct owner call from a bare constructor head when the test's file declares no root type of that name.
