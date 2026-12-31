# Fixture: owner_pin_absolute_import_equal

Spec: RIPR-SPEC-0197

## Given

A Rust 2021 integration test imports `::app::price` in its body.
It also names the same-named local static in `let _ = app::price;`.
The only call in the test is `price(0)`.

## When

The library changes from `n * 2` to `n * 3`.
Run `cargo xtask fixtures owner_pin_absolute_import_equal`.

## Then

The one return-value finding reads `weakly_exposed`. Both versions
return zero at the only input. The test passes on both revisions.

## Must Not

- Treat the import or the reference to the local static as an additional call.
- Give the change full credit because the assertion has an exact expected value.
