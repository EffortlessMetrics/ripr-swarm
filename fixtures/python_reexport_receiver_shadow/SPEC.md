# Fixture: python_reexport_receiver_shadow

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

`src/core/__init__.py` re-exports `price` from `src/core/impl.py`.
The test imports the implementation as `actual` and calls `actual(11)`,
keeping it related in both fixtures. Only `core.price(10)` tests the boundary.
A root `core.py` also defines `price`. With the project root first on
`sys.path`, the receiver calls the rival and both revisions pass.

## When

Line 2 changes from `amount > 10` to `amount >= 10`.

## Then

The only input that certainly reaches the owner is 11. The boundary call
could go to the rival, so the finding stays `weakly_exposed`.

```expected-classes
probe:src_core_impl.py:python_preview:6b6a26bf -> weakly_exposed
```

## Must Not

Credit `core.price(10)` to the owner or lose the separate call through
`actual(11)`.
