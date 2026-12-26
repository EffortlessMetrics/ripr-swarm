# Fixture: python_method_result_local_unchanged_key_weak

Spec: RIPR-SPEC-0238

Additional contract: #18730 review; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` sets `code = 10` and returns `{"code": code, "stable": 7}`. The edit changes `code = 10` to `code = 20`. The test binds `response = View().payload_for(500)` and asserts only `response["stable"] == 7`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the changed value feeds only the `"code"` key, and the test reads the `"stable"` key, which the edit does not change.

```expected-classes
probe:app_view.py:python_preview:13999c6a -> weakly_exposed
```

## Must Not

- Credit a result-local read of a key that the changed value does not feed.
