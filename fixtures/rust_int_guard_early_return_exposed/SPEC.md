# Fixture: rust_int_guard_early_return_exposed

Spec: RIPR-SPEC-0197
Spec: RIPR-SPEC-0108

## Given

`ratio(n: u32, d: u32) -> f64` returns early when the denominator is zero and divides otherwise. The diff changes the early `return 1.0;` to `return 0.0;` (#19534). The tail is a float division, outside the integer rule, so only the guard's own comparison can show which exit a test's call takes.

The only test asserts `ratio(3, 0) == 1.0`.

## When

```bash
cargo xtask fixtures rust_int_guard_early_return_exposed
```

or:

```bash
ripr check --root fixtures/rust_int_guard_early_return_exposed/input --diff fixtures/rust_int_guard_early_return_exposed/diff.patch --mode draft
```

## Then

The changed `return 0.0` reads `exposed`. The call's plain integer literal arguments make `d == 0` provably true on the `u32` parameters; the pinned `1.0` is the old returned value, so the assertion fails on the new code (RIPR-SPEC-0197, integer comparison guards).

## Must Not

Credit a pin whose arguments the evaluator cannot show take the guard: `ratio(3, 2)` reaches the opaque tail and stays `weakly_exposed`.
