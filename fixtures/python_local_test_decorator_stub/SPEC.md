# Fixture: python_local_test_decorator_stub

Spec: RIPR-SPEC-0238

## Given

A local decorator returns a nested function that does nothing.
The original test asserts `price(2) == 6`.

## When

The return value in `src/lib.py` changes from `n * 3` to `n * 4`.

## Then

The finding is `static_unknown` with `test_activation_unresolved`. Pytest runs the
replacement and passes on both revisions.

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> static_unknown
```

## Must Not

Credit the original assertion or describe the replacement as skipped.
