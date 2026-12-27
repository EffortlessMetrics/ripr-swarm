# Fixture: python_widened_equality_boundary

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

A pytest test checks `label(1) == "one"`.

## When

The diff widens `n == 1` to `n <= 1`.

## Then

Both versions return the asserted string for input 1. A distinguishing input lies strictly below 1.

```expected-classes
probe:src_fx_core.py:python_preview:c6a7e366 -> weakly_exposed
```

## Must Not

Treat equality as a distinguishing input for this operator edit.
