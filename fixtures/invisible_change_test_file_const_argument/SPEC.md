# Fixture: invisible_change_test_file_const_argument

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20188

## Given

`price` returns `q * r + 1` and the diff changes it to `q + r + 1`. The only
related test file declares `const A: u32 = 2;` and asserts
`assert_eq!(price(A, A), 5)`. At 2 the two versions return 5 and 5, so the test
passes for either version.

## When

`cargo xtask fixtures invisible_change_test_file_const_argument` runs the public diff analyzer.

## Then

The return-value finding is not `exposed`. A const the test's file declares
once, as an unattributed integer item in the test's own scope, is that literal
at the call, so the #8659 reading folds the asserted call and finds the same
value on both versions.

```expected-classes
probe:src_lib.rs:return_value:1f288dd3 -> weakly_exposed
```

## Must Not

- Promote the change to `exposed` from an assertion whose const input folds
  equal under the changed and the baseline expression.
- Use mutation-runtime outcome vocabulary.
