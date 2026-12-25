# Fixture: python_conditional_class_ambiguous

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

Both arms of `if sys.version_info >= (3, 11):` define `Deadline`. A test asserts the
exact error message of the first arm's `shift`.

## When

The error message in the first arm changes.

## Then

`Deadline.shift` owns a `static_unknown` finding whose limit says which definition
runs is not established.

## Must Not

Read `exposed`: an interpreter older than 3.11 runs the other definition.
