# Fixture: python_method_result_local_read_alias_read_exposed

Spec: RIPR-SPEC-0238

Additional contract: #18742; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` returns `{"items": [1, 3], "status": status}`. The edit changes `[1, 2]` to `[1, 3]`. The test binds `response = View().payload_for(500)`, binds `items = response["items"]`, asserts `len(items) == 2`, and asserts `response["items"] == [1, 3]`. The real test fails before the edit and passes after it.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `exposed`. `items` is only read, so the comparison on `response["items"]` still reads the changed value.

```expected-classes
probe:app_view.py:python_preview:e3877bf5 -> exposed
```

## Must Not

- Withhold credit because a value read out of the local is bound to a name that is only read.
