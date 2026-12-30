# Fixture: invisible_change_repeated_local_argument

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20188

## Given

`price` returns `q * r + 1` and the diff changes it to `q + r + 1`. The only
related test binds `let a = 2;` and asserts `assert_eq!(price(a, a), 5)`. At
`a = 2` the two versions return 5 and 5, so the test passes for either version.

## When

`cargo xtask fixtures invisible_change_repeated_local_argument` runs the public diff analyzer.

## Then

The return-value finding is not `exposed`. A local bound once to an integer
literal and passed twice is that literal in both places, so the #8659 reading
folds the asserted call and finds the same value on both versions.

```expected-classes
probe:src_lib.rs:return_value:1f288dd3 -> weakly_exposed
```

## Must Not

- Promote the change to `exposed` from an assertion whose repeated let-bound
  input folds equal under the changed and the baseline expression.
- Use mutation-runtime outcome vocabulary.
