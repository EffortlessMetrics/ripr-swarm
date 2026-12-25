# Fixture: python_guarded_field_retained

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0260
Spec: RIPR-SPEC-0108

## Given

The test writes a different key into the instance dictionary through `vars(rec).update(other="error")`.

## When

The guarded assignment changes from `"error"` to `"fault"`.

## Then

The assertion reads the changed field. Pytest passes on the original and fails on the mutant.

```expected-classes
probe:shop_route.py:python_preview:52d3f321 -> exposed
```

## Must Not

Treat a write to a different literal key as a replacement of the observed field.
