# Fixture: python_method_result_local_nested_get_clear_weak

Spec: RIPR-SPEC-0238

Additional contract: #18742; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` returns `{"items": [1, 3], "status": status}`. The edit changes `[1, 2]` to `[1, 3]`. The test binds `response = View().payload_for(500)`, calls `response.get("items").clear()`, and asserts `response["items"] == []`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`. The test clears the changed list through `response.get("items")` before the comparison reads it, so the comparison does not see the changed value.

```expected-classes
probe:app_view.py:python_preview:e3877bf5 -> weakly_exposed
```

## Must Not

- Credit a result local whose nested value a mutating method changes through a read chain (`r.get(...).clear()`).
