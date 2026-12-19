# Fixture: invisible_change_let_bound_argument

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17956

## Given

`scale` returns `n * 2` and the diff changes it to `n * 3`. The only related
test binds `let n = 0;` and asserts `assert_eq!(scale(n), 0)`. At `n = 0`
both versions return 0, so the test passes for either version.

## When

`cargo xtask fixtures invisible_change_let_bound_argument` runs the public diff analyzer.

## Then

The return-value finding is not `exposed`. An argument that names one
immutable `let` of an integer literal is that literal, so the #8659 reading
folds the asserted call and finds the same value on both versions.

```expected-classes
probe:src_lib.rs:return_value:a8e18ea1 -> weakly_exposed
```

## Must Not

- Promote the change to `exposed` from an assertion whose let-bound literal
  input folds equal under the changed and the baseline expression.
- Use mutation-runtime outcome vocabulary.
