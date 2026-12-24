# Fixture: invisible_change_other_exit_control

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20528

## Given

`bump` returns `None` above 100 and otherwise `Some(n * 2)`; the diff changes
the last line to `Some(n * 3)`. The only related test asserts
`bump(200) == None` and `bump(2) == Some(6)`. The baseline returns `Some(4)`
at 2, so the second assertion fails there.

## When

`cargo xtask fixtures invisible_change_other_exit_control` runs the public diff analyzer.

## Then

The return-value finding stays `exposed`: one asserted input reaches the
changed expression and separates the versions.

```expected-classes
probe:src_lib.rs:return_value:6abe99d7 -> exposed
```

## Must Not

- Withhold the credit because another asserted call returns at the guard.
- Use mutation-runtime outcome vocabulary.
