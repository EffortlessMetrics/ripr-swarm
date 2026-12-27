# Fixture: python_normalizing_wrapper_type_only_rejects

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same `tail` edit as `python_normalizing_wrapper_type_only_absorbs`, but the test compares the bare result: `tail(2, [3, 2, 1]) == [2, 1]` (#17642).

## When

`tail` returns `tuple(seq[-n:])` instead of `seq[-n:]`. The tuple `(2, 1)` is not equal to the list `[2, 1]`, so the test fails on the edit.

## Then

One `exposed` finding: without a normalizing wrapper the assertion reads the result's type and keeps its credit.

## Must Not

Treat every container-type edit as invisible. This control bounds the #17642 demotion to owner calls under a normalizing wrapper.
