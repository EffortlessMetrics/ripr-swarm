# Fixture: rust_field_construction_inline_other_branch_call

Spec: RIPR-SPEC-0443

Owner: analysis-fixtures

Issue: #16524

## Given

The two arms of `if dx > 0` share a line. The edit changes only the
then-arm initializer from `y: 0` to `y: 1`. The test reads
`origin_shift(-1).y` and expects the else-arm value 9 on both versions.

## When

`ripr check` analyzes the field initializer against that test.

## Then

The `field_construction` finding reads `weakly_exposed`.

```expected-classes
probe:src_lib.rs:field_construction:6c12f323 -> weakly_exposed
probe:src_lib.rs:return_value:53eff910 -> weakly_exposed
```

## Must Not

- Credit the field read for an initializer the call skips.
