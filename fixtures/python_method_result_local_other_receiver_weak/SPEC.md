# Fixture: python_method_result_local_other_receiver_weak

Spec: RIPR-SPEC-0238

Additional contract: #17650; RIPR-SPEC-0108 (honesty corpus).

## Given

The same `View.patch_cache_headers` edit as
`python_method_result_local_subscript_exposed`. The test reads `View.max_age`
but binds `response = Other().patch_cache_headers(Response(500))`, a test
class with its own `patch_cache_headers`, and asserts its `Cache-Control`.
The real test passes on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: a local holding another receiver's
same-named method result is not the owner's output.

```expected-classes
probe:app_cache.py:python_preview:faf3b5d9 -> weakly_exposed
```

## Must Not

- Credit a result local whose receiver is not bound to the owner's class.
