# Fixture: invisible_change_format_width

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20337

## Given

`padded` pads a number to three columns and the diff changes that to four. The
only related test asserts `assert_eq!(padded(12345), "12345")`. Five digits
fill either width, so the test passes for either version.

## When

`cargo xtask fixtures invisible_change_format_width` runs the public diff analyzer.

## Then

The return-value finding is not `exposed`. Both versions are evaluated at the
asserted number and return the same text.

```expected-classes
probe:src_lib.rs:return_value:0a7e614f -> weakly_exposed
```

## Must Not

- Promote the change to `exposed` from an assertion whose input gives the same
  value on both versions.
- Use mutation-runtime outcome vocabulary.
