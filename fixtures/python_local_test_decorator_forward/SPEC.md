# Fixture: python_local_test_decorator_forward

Spec: RIPR-SPEC-0238

## Given

A local decorator returns a nested function that calls the original test.
The original test asserts `price(2) == 6`.

## When

The return value in `src/lib.py` changes from `n * 3` to `n * 4`.

## Then

The finding is `exposed`. Pytest reaches the assertion and fails after the edit.

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Lose credit merely because the test uses a local decorator.
