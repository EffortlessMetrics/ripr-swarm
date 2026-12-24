# Fixture: invisible_change_other_exit

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #20528

## Given

`bump` returns `None` above 100 and otherwise `Some(n * 2)`; the diff changes
the last line to `Some(n * 3)`. The only related test asserts
`bump(200) == None` and `bump(0) == Some(0)`. The first call returns at the
guard. At 0 both versions return `Some(0)`, so the test passes for either
version.

## When

`cargo xtask fixtures invisible_change_other_exit` runs the public diff analyzer.

## Then

The return-value finding is not `exposed`. The two versions differ only in the
returned expression, so a call returns the same value in both when the
expression agrees there or when an unchanged guard returns first.

```expected-classes
probe:src_lib.rs:return_value:6abe99d7 -> weakly_exposed
```

## Must Not

- Promote the change to `exposed` from exact assertions that no call uses to
  tell the versions apart.
- Use mutation-runtime outcome vocabulary.
