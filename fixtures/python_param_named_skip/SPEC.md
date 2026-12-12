# Fixture: python_param_named_skip

Spec: RIPR-SPEC-0238

## Given

A test calls `price(2)` and expects 6. Its only parameter row uses `marks=[skip]`, where the module assigns `skip = pytest.mark.skip(reason="backend unavailable")`.

## When

The diff changes `return n * 3` to `return n * 4`.

## Then

The finding reads `weakly_exposed`. Pytest skips the only case on both versions. The finding names `pytest.mark.skip` as the reason the test never runs.

```expected-classes
probe:src_lib.py:python_preview:b54b5c85 -> weakly_exposed
```

## Must Not

Credit the skipped case as an assertion that observes the changed return value.
