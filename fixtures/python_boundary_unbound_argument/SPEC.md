# Fixture: python_boundary_unbound_argument

Spec: RIPR-SPEC-0028

## Given

An unread argument prevents the boundary call.

## When

The comparison in `price` changes from `>` to `>=` at 100.

## Then

Python raises NameError while evaluating the second argument on both versions. The owner is never entered. The exact assertion supplies no boundary witness.

## Must Not

Report the changed predicate as `exposed` (#16324).
