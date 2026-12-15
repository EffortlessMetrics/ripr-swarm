# Fixture: python_reexport_receiver_control

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`src/core/__init__.py` re-exports `price` from `src/core/impl.py`.
The test imports the implementation as `actual` and calls `actual(11)`,
keeping it related in both fixtures. Only `core.price(10)` tests the boundary.
The package is the only `core` available. The boundary assertion fails
on the original revision and passes after the edit.

## When

Line 2 changes from `amount > 10` to `amount >= 10`.

## Then

The package re-exports the changed function. Its receiver supplies the
distinguishing input 10, so the finding is `exposed`.

```expected-classes
probe:src_core_impl.py:python_preview:6b6a26bf -> exposed
```

## Must Not

Withhold the boundary input merely because the call uses a package receiver.
