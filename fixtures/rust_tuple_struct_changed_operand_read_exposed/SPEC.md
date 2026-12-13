# Fixture: rust_tuple_struct_changed_operand_read_exposed

Spec: RIPR-SPEC-0225

Owner: analysis-fixtures

Issue: #18866

## Given

The credited control for `rust_tuple_struct_unchanged_operand_read`. The same
owner and test, but the edit changes the first operand of
`Size(n * 1024, n)` to `n * 1000`. The test reads that operand,
`assert_eq!(Size::kb(2).0, 2048)`, so it passes on the old code and fails on
the new.

## When

`cargo xtask fixtures rust_tuple_struct_changed_operand_read_exposed` runs the public diff analyzer.

## Then

The return-value finding keeps `exposed`. The assertion reads the operand the
diff changed, so the unchanged-operand reading does not withhold its credit.

```expected-classes
probe:src_lib.rs:return_value:78d07e6a -> weakly_exposed
```

History-sync join (#17712): the joined tree carries the public
observation rule, which leaves the positional read unconfirmed
(`observation_unverified`). The block records the joined reading; the
intended reading above is restored by #17712.

## Must Not

- Lower the finding because the constructor has another operand the diff
  left alone.
- Use mutation-runtime outcome vocabulary.
