# Fixture: invisible_change_owner_named_in_prose

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17956

## Given

`scale` returns `n * 2` and the diff changes it to `n * 3`. The only related
test asserts `assert_eq!(scale(0), 0, "scale of zero")` under a comment that
also names `scale`. At `n = 0` both versions return 0, so the test passes for
either version.

## When

`cargo xtask fixtures invisible_change_owner_named_in_prose` runs the public diff analyzer.

## Then

The return-value finding is not `exposed`. The owner's name in the comment and
in the assertion message is prose, not a call, so the #8659 reading still
folds the one asserted call and finds the same value on both versions.

```expected-classes
probe:src_lib.rs:return_value:a8e18ea1 -> weakly_exposed
```

## Must Not

- Count the owner's name inside a comment or a string as a call of the owner.
- Promote the change to `exposed` from an assertion whose literal input folds
  equal under the changed and the baseline expression.
- Use mutation-runtime outcome vocabulary.
