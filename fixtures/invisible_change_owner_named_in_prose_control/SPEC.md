# Fixture: invisible_change_owner_named_in_prose_control

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17956

## Given

`scale` returns `n * 2` and the diff changes it to `n * 3`. The only related
test asserts `assert_eq!(scale(4), 12, "scale of four")` under a comment that
also names `scale`. At `n = 4` the two versions return 8 and 12, so the test
fails for the old version.

## When

`cargo xtask fixtures invisible_change_owner_named_in_prose_control` runs the public diff analyzer.

## Then

The return-value finding stays `exposed`: the asserted input reaches a
difference, and the prose mentions of the owner change nothing.

```expected-classes
probe:src_lib.rs:return_value:a8e18ea1 -> exposed
```

## Must Not

- Withhold credit from an assertion whose literal input separates the versions
  because a comment or message names the owner.
- Use mutation-runtime outcome vocabulary.
