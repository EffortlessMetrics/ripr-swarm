# Fixture: python_guarded_field_replaced

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0260
Spec: RIPR-SPEC-0108

## Given

The test writes `"error"` to the same field through `vars(rec).update(last="error")`, a namespace write without a subscript store.

## When

The guarded assignment changes from `"error"` to `"fault"`.

## Then

The test restores the original value before its assertion. Pytest passes on both versions.

```expected-classes
probe:shop_route.py:python_preview:52d3f321 -> weakly_exposed
```

## Must Not

Credit a test that restores the previous value.
