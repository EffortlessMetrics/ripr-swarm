# Fixture: rust_str_guard_early_return_skips_guard

Spec: RIPR-SPEC-0197
Spec: RIPR-SPEC-0108

## Given

`similarity(a: &str, b: &str) -> f64` returns early when both arguments are empty, and computes a distance ratio otherwise. The diff changes the early `return 1.0;` to `return 0.0;` (#19534). The owner has a computed sibling exit, so a pinned literal could come from either exit unless the test's arguments are shown to take the guard.

The only test asserts `similarity("a", "a") == 1.0`. Non-empty arguments skip the early return, and the computed tail also returns `1.0` for equal strings.

## When

```bash
cargo xtask fixtures rust_str_guard_early_return_skips_guard
```

or:

```bash
ripr check --root fixtures/rust_str_guard_early_return_skips_guard/input --diff fixtures/rust_str_guard_early_return_skips_guard/diff.patch --mode draft
```

## Then

The changed `return 0.0` stays `weakly_exposed`: the pinned call never takes the changed early return, so the assertion passes on both versions.

## Must Not

Read `exposed` because a pinned literal equals the early return's old value while the tail produces it.
