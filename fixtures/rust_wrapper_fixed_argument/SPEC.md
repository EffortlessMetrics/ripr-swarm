# Fixture: rust_wrapper_fixed_argument

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20135

## Given

A private helper changes from `2 * count` to `3 * count`. Its only caller is
`pub fn sample_weight(_label: &str) -> u32 { weight(0) }`, and the one test
asserts `sample_weight("empty") == 0`. Both helpers return 0 for 0, so the test passes on both.

## When

`cargo xtask fixtures rust_wrapper_fixed_argument` runs the public diff analyzer.

## Then

The return-value finding is `weakly_exposed`. Infection reads `weak` and names
the call `weight(0)`.

```expected-classes
probe:src_lib.rs:return_value:b0c4be03 -> weakly_exposed
```

## Must Not

- Credit the exact assertion on the wrapper when the wrapper always hands the
  helper an input at which both versions agree.
