# Fixture: python_class_body_if_method_other_method_tested

Spec: RIPR-SPEC-0028

## Given

`Box.dump` is written under `if writer is not None:` in the class body. The edit
changes what it returns. The only test calls `Box.size` and passes before and
after the edit.

## When

`cargo xtask fixtures python_class_body_if_method_other_method_tested`

## Then

The finding belongs to `Box.dump` and reads `no_static_path`: no test calls that
method (#21803).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:5c96e19f -> no_static_path
```

## Must Not

A test of another method of the class must not credit the edit.
