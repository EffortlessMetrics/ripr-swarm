# Fixture: rust_owner_return_pin_shadowed_vec_macro

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #6900

## Given

The crate defines its own `macro_rules! vec` that expands to `return 6`. The
owner invokes `vec![0u8]` before its tail, and the tail changes from `4 * x`
to `3 * x`. The only test pins `assert_eq!(owner(2), 6)`. The shadow returns
6 on every call, so the test passes on the old code and on the new code.

## When

`cargo xtask fixtures rust_owner_return_pin_shadowed_vec_macro` runs the public diff analyzer.

## Then

The changed tail carries one `return_value` finding. It does not read
`exposed`: the owner body invokes a trusted macro name the owner's crate
rebinds, so the owner-return pin cannot establish the owner's return paths.

## Must Not

- Read `exposed` because `vec!` is trusted by spelling alone.
