# Fixture: python_boundary_unresolved_case_id

Spec: RIPR-SPEC-0028

## Given

An unread pytest case ID prevents collection.

## When

The comparison in `price` changes from `>` to `>=` at 100.

## Then

Python evaluates the ID while defining the test. Pytest collects zero tests on either version because the ID raises NameError. The exact assertion supplies no boundary witness.

## Must Not

Report the changed predicate as `exposed` (#16324).
