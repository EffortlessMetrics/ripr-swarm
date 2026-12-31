# Fixture: owner_pin_absolute_import

Spec: RIPR-SPEC-0197

## Given

An integration test in the Rust 2021 package `app` reads a local static
as `app::price` and imports the library function with `use ::app::price;`.
Only the function can answer the call `price(2)`.

## When

The return expression in the library changes from `n * 2` to `n * 3`.
Run `cargo xtask fixtures owner_pin_absolute_import`.

## Then

The one return-value finding reads `exposed`. The assertion expects 6.
The old function returns 4 and the new function returns 6.

## Must Not

- Let the local module take the absolute import.
- Infer the same binding for a relative import or for Rust 2015.
