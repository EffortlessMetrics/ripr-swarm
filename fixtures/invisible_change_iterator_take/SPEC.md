# Fixture: invisible_change_iterator_take

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20337

## Given

`first_items` keeps two items and the diff changes that to three. The only
related test asserts `assert_eq!(first_items(&[1]), vec![1])`. One item is
kept under either limit, so the test passes for either version.

## When

`cargo xtask fixtures invisible_change_iterator_take` runs the public diff analyzer.

## Then

The return-value finding is not `exposed`. Both versions are evaluated at the
asserted slice and return the same list.

```expected-classes
probe:src_lib.rs:return_value:370b259d -> weakly_exposed
```

## Must Not

- Promote the change to `exposed` from an assertion whose input gives the same
  value on both versions.
- Use mutation-runtime outcome vocabulary.
