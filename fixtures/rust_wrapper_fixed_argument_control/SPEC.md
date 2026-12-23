# Fixture: rust_wrapper_fixed_argument_control

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20135

## Given

A private helper changes from `2 * count` to `3 * count`. Its only caller is
`pub fn sample_weight(_label: &str) -> u32 { weight(7) }`, and the one test
asserts `sample_weight("empty") == 21`. The old helper returns 14 for 7, so the test fails on
it.

## When

`cargo xtask fixtures rust_wrapper_fixed_argument_control` runs the public diff analyzer.

## Then

The return-value finding stays `exposed`.

```expected-classes
probe:src_lib.rs:return_value:b0c4be03 -> exposed
```

## Must Not

- Withhold credit only because the wrapper hands the helper a fixed argument.
