# Fixture: invisible_change_let_bound_argument_control

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17956

## Given

`scale` returns `n * 2` and the diff changes it to `n * 3`. The only related
test binds `let n = 4;` and asserts `assert_eq!(scale(n), 12)`. At `n = 4`
the two versions return 8 and 12, so the test fails for the old version.

## When

`cargo xtask fixtures invisible_change_let_bound_argument_control` runs the public diff analyzer.

## Then

The return-value finding stays `exposed`: the let-bound input reaches a
difference between the versions.

```expected-classes
probe:src_lib.rs:return_value:a8e18ea1 -> exposed
```

## Must Not

- Withhold credit from an assertion whose let-bound literal input separates
  the versions.
- Use mutation-runtime outcome vocabulary.
