# Fixture: invisible_change_repeated_local_argument_control

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20188

## Given

`price` returns `q * r + 1` and the diff changes it to `q + r + 1`. The only
related test binds `let a = 3;` and asserts `assert_eq!(price(a, a), 7)`. At
`a = 3` the two versions return 10 and 7, so the test fails for the old version.

## When

`cargo xtask fixtures invisible_change_repeated_local_argument_control` runs the public diff analyzer.

## Then

The return-value finding stays `exposed`: the repeated let-bound input
reaches a difference between the versions.

```expected-classes
probe:src_lib.rs:return_value:1f288dd3 -> exposed
```

## Must Not

- Withhold credit from an assertion whose repeated let-bound input separates
  the versions.
- Use mutation-runtime outcome vocabulary.
