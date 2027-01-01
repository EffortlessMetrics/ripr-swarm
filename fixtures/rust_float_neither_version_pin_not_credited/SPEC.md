# Fixture: rust_float_neither_version_pin_not_credited

Spec: RIPR-SPEC-0094

## Given

Issue #20124. `base_rate` returns a float literal as its whole tail, and
`tier_rate` returns one from an arm of the match that is its whole body. The
diff changes each literal from `100.0` to `100.5` and changes nothing else in
either function. The tests pin `base_rate(0)` to `7.25` and `tier_rate(0)` to
`100.25`. Neither pin equals either returned literal, so each test fails
before and after the change.

## When

```bash
cargo xtask fixtures rust_float_neither_version_pin_not_credited
```

## Then

Every call of `base_rate` returns the old literal before the diff and the new
one after it. A call of `tier_rate` that takes the changed arm does the same,
and one that takes another arm returns the same value in both versions. An
exact pin of the bare owner call against a float equal to neither literal
cannot tell the versions apart, so neither the owner-return pin nor the arm
selection confirms it, and no finding reads `exposed`.

```expected-classes
probe:src_lib.rs:return_value:e4931ea2 -> weakly_exposed
probe:src_lib.rs:match_arm:1c5cfdd4 -> weakly_exposed
```

## Must Not

- Credit a changed float literal tail or tail match arm through a pin of a
  float that neither version returns.
- Use mutation-runtime outcome vocabulary.
