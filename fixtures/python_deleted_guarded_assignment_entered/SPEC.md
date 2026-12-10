# Fixture: python_deleted_guarded_assignment_entered

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108
Spec: RIPR-SPEC-0156

## Given

An exact pytest assertion checks a total of 2000.

## When

The diff removes a discount assignment inside `if total > 1000`. A second assignment keeps the guard in both versions.

## Then

At 2000, removing the discount changes 1951 to 2001. The exact assertion fails. The finding belongs to the deleted assignment in the base file.

```expected-classes
probe:src_cart.py:python_preview:e6f0d3b6 -> exposed
```

## Must Not

Lose credit for the assertion that observes the deleted assignment.
