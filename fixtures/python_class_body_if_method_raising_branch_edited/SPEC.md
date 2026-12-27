# Fixture: python_class_body_if_method_raising_branch_edited

Spec: RIPR-SPEC-0028

## Given

`Box.dump` has two versions, one under `if` and one under `else`. The edit
changes a default of the `else` version, which only raises. The test compares
the result of the other version and passes before and after the edit.

## When

`cargo xtask fixtures python_class_body_if_method_raising_branch_edited`

## Then

The finding reads `static_unknown` and says that another branch of the class body
also defines `Box.dump` (#21803).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:76187c62 -> static_unknown
```

## Must Not

A result that only the other version can return must not credit the edit.
