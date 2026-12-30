# Fixture: rust_tolerance_macro_early_return_exposed

Spec: RIPR-SPEC-0197
Spec: RIPR-SPEC-0108

## Given

`similarity(a: &str, b: &str) -> f64` returns early when both strings are empty. The diff changes the early `return 1.0;` to `return 0.0;` (#19534). The test file defines strsim's `assert_delta!` tolerance macro (`if ($x - $y).abs() > $d { panic!(..) }`) and the only test calls `assert_delta!(1.0, similarity("", ""), 0.1)`.

## When

```bash
cargo xtask fixtures rust_tolerance_macro_early_return_exposed
```

or:

```bash
ripr check --root fixtures/rust_tolerance_macro_early_return_exposed/input --diff fixtures/rust_tolerance_macro_early_return_exposed/diff.patch --mode draft
```

## Then

The changed `return 0.0` reads `exposed`. The empty literals provably take the guard, and the macro evaluated exactly in `f64` accepts the old value (`|1.0 - 1.0| > 0.1` is false) and panics on the new one (`|1.0 - 0.0| > 0.1` is true), so the test tells the versions apart (RIPR-SPEC-0197, same-file tolerance macros).

## Must Not

Credit the macro when its delta accepts both versions (row `math_wide_delta_accepts_both` in `crates/ripr/tests/early_return_tolerance_macro.rs`).
