# Fixture: rust_tuple_struct_unchanged_operand_read

Spec: RIPR-SPEC-0225

Owner: analysis-fixtures

Issue: #18866

## Given

`Size::kb` returns the tuple struct `Size(n * 1024, n + 1)`, and the edit
changes only its second operand from `n` to `n + 1`. The only test reads the
first operand of the owner's result: `assert_eq!(Size::kb(2).0, 2048)`. It
passes on the old code and on the new.

## When

`cargo xtask fixtures rust_tuple_struct_unchanged_operand_read` runs the public diff analyzer.

## Then

The return-value finding stays `weakly_exposed`. The assertion reaches the
owner's result only through operand `0`, which holds the same value on both
versions. The type name `Size` in the call path shares a token with the
changed line and confirms nothing.

```expected-classes
probe:src_lib.rs:return_value:61727541 -> weakly_exposed
```

## Must Not

- Promote the finding to `exposed` because the assertion's call path names
  the constructed type.
- Use mutation-runtime outcome vocabulary.
