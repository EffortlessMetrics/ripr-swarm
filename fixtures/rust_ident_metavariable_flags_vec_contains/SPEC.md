# Fixture: rust_ident_metavariable_flags_vec_contains

Spec: RIPR-SPEC-0108
Issue: #11113

## Given

The real `bitflags` crate's shape: `macro_rules! test_flags` declares `struct $name` and hands `$name` to `__impl_flags!`, which spells `impl $crate::Flags for $PublicBitFlags` with `$PublicBitFlags:ident`. It also names the trait in a qualified path and has a lifetime-generic `impl<'a> From<&'a u8>`. The test file calls `test_flags!` with a doc comment that says "Flags", and `cases` asserts `value.contains(..)` on a `Vec<(&str, TestFlags)>`, which is `slice::contains`.

## When

The trait default method `Flags::contains` changes its comparison from `==` to `!=`.

## Then

The finding for the changed predicate is not `exposed` or `weakly_exposed`, and `cases` is related by name only (`weak_token_substring`). An `$name:ident` metavariable expands to one identifier, and no local macro call or definition spells `Vec`, so no expansion implements `Flags` for a `Vec`.

## Must Not

- Read `Vec::contains` as a direct call of `Flags::contains` because the implementing macro's self type is a metavariable (#11113).
- Accept a missing finding or a missing related test as a non-promotion pass.
