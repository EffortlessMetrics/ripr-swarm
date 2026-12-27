# Fixture: python_method_result_local_read_alias_changed_weak

Spec: RIPR-SPEC-0238

Additional contract: #18742; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` returns `{"items": [1, 3], "status": status}`. The edit changes `[1, 2]` to `[1, 3]`. The test binds `response = View().payload_for(500)`, binds `inner = response["items"]`, calls `inner.clear()`, and asserts `response["items"] == []`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`. `inner` is the same list as `response["items"]`, so clearing it changes the value the comparison reads.

```expected-classes
probe:app_view.py:python_preview:e3877bf5 -> weakly_exposed
```

## Must Not

- Credit a result local when a name bound to a value read out of it is later changed.
