# Fixture: rust_str_guard_early_return_exposed

Spec: RIPR-SPEC-0197
Spec: RIPR-SPEC-0108

## Given

`similarity(a: &str, b: &str) -> f64` returns early when both arguments are empty, and computes a distance ratio otherwise. The diff changes the early `return 1.0;` to `return 0.0;` (#19534). The owner has a computed sibling exit, so a pinned literal could come from either exit unless the test's arguments are shown to take the guard.

The only test asserts `similarity("", "") == 1.0`.

## When

```bash
cargo xtask fixtures rust_str_guard_early_return_exposed
```

or:

```bash
ripr check --root fixtures/rust_str_guard_early_return_exposed/input --diff fixtures/rust_str_guard_early_return_exposed/diff.patch --mode draft
```

## Then

The changed `return 0.0` reads `exposed`. Both literal arguments are plain empty strings, so `a.is_empty() && b.is_empty()` is provably true on the `&str` parameters; the pinned `1.0` is the old returned value, so the assertion fails on the new code (RIPR-SPEC-0197, early-return literal guards).

## Must Not

Credit a pin whose arguments the evaluator cannot show take the guard (see the two sibling controls).
