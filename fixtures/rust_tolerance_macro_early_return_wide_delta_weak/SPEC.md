# Fixture: rust_tolerance_macro_early_return_wide_delta_weak

Spec: RIPR-SPEC-0197
Spec: RIPR-SPEC-0108

## Given

The same owner and diff as `rust_tolerance_macro_early_return_exposed` (`return 1.0;` to `return 0.0;` behind an empty-string guard), but the test calls `assert_delta!(1.0, similarity("", ""), 1.5)`: the delta is wider than the change.

## When

```bash
cargo xtask fixtures rust_tolerance_macro_early_return_wide_delta_weak
```

## Then

The changed return stays at its earlier reading, not `exposed`: `|1.0 - 1.0| > 1.5` and `|1.0 - 0.0| > 1.5` are both false, so the macro accepts both versions and the test cannot notice the change.

## Must Not

Promote a tolerance check that passes on both versions.
