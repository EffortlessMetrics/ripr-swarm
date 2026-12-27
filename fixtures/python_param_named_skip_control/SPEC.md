# Fixture: python_param_named_skip_control

Spec: RIPR-SPEC-0238

## Given

A test calls `price(2)` and expects 6. Its only parameter row uses `marks=[skip]`, where the module assigns `skip = pytest.mark.skipif(False, reason="backend available")`.

## When

The diff changes `return n * 3` to `return n * 4`.

## Then

The finding reads `exposed`. The condition is false. Pytest runs the test, which passes on the old expression and fails on the new one.

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> exposed
```

## Must Not

Discard the running case because its mark is named `skip`.
