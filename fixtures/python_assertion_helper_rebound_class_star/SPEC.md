# Fixture: python_assertion_helper_rebound_class_star

Spec: RIPR-SPEC-0238

## Given

The test module imports the production class, then `from tests.other import *`, which rebinds `Stats` to a class whose same-named method never writes the field.

## When

The expanded counter update changes to `+=`.

## Then

The finding stays `weakly_exposed` and names no repair placement or verify command: the test never constructs the owner class. Pytest passes on both the original and a deleted-write mutant.

## Must Not

Offer a runnable repair target at a test whose receiver the module rebinds to another class (#18806 review).
