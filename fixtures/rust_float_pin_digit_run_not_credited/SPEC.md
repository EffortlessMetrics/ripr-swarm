# Fixture: rust_float_pin_digit_run_not_credited

Spec: RIPR-SPEC-0094

## Given

Issue #20083. `normalized` returns a float literal behind an emptiness guard.
The diff changes that literal from `100.0` to `100.5`. The only test pins
`normalized("", "")` to `100.25`, which is neither value, so the test fails
before and after the change. The pin and the changed literal share only the
digit run `100` before the decimal point.

## When

```bash
cargo xtask fixtures rust_float_pin_digit_run_not_credited
```

## Then

A float literal is one value. The changed expression's tokens are unchanged,
but its digit run `100` found inside the pinned float `100.25` confirms only
when that literal equals, by value, a number the changed or removed
expression spells. `100.25` equals neither, so the pin confirms nothing, and
no finding reads `exposed`.

```expected-classes
probe:src_lib.rs:return_value:6a74698f -> weakly_exposed
```

## Must Not

- Credit a changed float literal because a pinned float shares a run of
  digits with it.
- Use mutation-runtime outcome vocabulary.
