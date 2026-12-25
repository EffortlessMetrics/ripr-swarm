# Fixture: invisible_change_test_file_const_argument_control

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20188

## Given

`price` returns `q * r + 1` and the diff changes it to `q + r + 1`. The only
related test file declares `const A: u32 = 3;` and asserts
`assert_eq!(price(A, A), 7)`. At 3 the changed version returns 7 and the
baseline returns 10, so the test fails for the baseline.

## When

`cargo xtask fixtures invisible_change_test_file_const_argument_control` runs the public diff analyzer.

## Then

The return-value finding stays `exposed`. The const is read as 3, where the
changed expression gives 7 and the baseline gives 10, so the assertion tells
the versions apart.

```expected-classes
probe:src_lib.rs:return_value:1f288dd3 -> exposed
```

## Must Not

- Withhold `exposed` from an assertion whose const input gives different
  values under the changed and the baseline expression.
- Use mutation-runtime outcome vocabulary.
