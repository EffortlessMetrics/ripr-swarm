# Fixture: python_widened_equality_changed_return

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

A pytest test checks `label(0) == "0B"`.

## When

The diff widens `n == 1` to `n <= 1`.

## Then

The original function returns the asserted string for 0. The changed function returns "one", and pytest fails.

```expected-classes
probe:src_fx_core.py:python_preview:c6a7e366 -> exposed
```

## Must Not

Treat equality as a distinguishing input for this operator edit.
