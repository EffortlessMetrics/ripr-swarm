# Fixture: invisible_change_iterator_take_control

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20337

## Given

`first_items` keeps two items and the diff changes that to three. The related
test asserts `assert_eq!(first_items(&[1, 2, 3]), vec![1, 2, 3])`, which fails
on the version that keeps two.

## When

`cargo xtask fixtures invisible_change_iterator_take_control` runs the public diff analyzer.

## Then

The return-value finding stays `exposed`: the asserted slice separates the
two versions.

```expected-classes
probe:src_lib.rs:return_value:370b259d -> exposed
```

## Must Not

- Withhold credit from an assertion whose input separates the two versions.
- Use mutation-runtime outcome vocabulary.
