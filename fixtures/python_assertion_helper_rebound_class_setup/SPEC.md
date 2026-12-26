# Fixture: python_assertion_helper_rebound_class_setup

Spec: RIPR-SPEC-0238

## Given

A unittest `setUp` builds `self.stats = Stats()` after the test module rebinds `Stats = Other`, a class whose same-named method never writes the field.

## When

The expanded counter update changes to `+=`.

## Then

The finding stays `weakly_exposed` and names no repair placement or verify command: the test never constructs the owner class. Pytest passes on both the original and a deleted-write mutant.

## Must Not

Offer a runnable repair target at a test whose receiver the module rebinds to another class (#18806 review).
