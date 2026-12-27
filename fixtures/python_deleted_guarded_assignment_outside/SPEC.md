# Fixture: python_deleted_guarded_assignment_outside

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108
Spec: RIPR-SPEC-0156

## Given

An exact pytest assertion checks a total of 100.

## When

The diff removes a discount assignment inside `if total > 1000`. A second assignment keeps the guard in both versions.

## Then

At 100, the guard is false. The assertion passes before and after the deletion. The finding belongs to the deleted assignment in the base file.

```expected-classes
probe:src_cart.py:python_preview:e6f0d3b6 -> weakly_exposed
```

## Must Not

Credit the exact assertion for an assignment its input cannot reach.
