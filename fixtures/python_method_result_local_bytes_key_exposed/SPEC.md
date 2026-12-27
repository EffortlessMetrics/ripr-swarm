# Fixture: python_method_result_local_bytes_key_exposed

Spec: RIPR-SPEC-0238

Additional contract: #18742 (selector namespaces).

## Given

`View.payload_for` returns a dict with the string key `"code"` and the bytes key `b"code"`. The edit changes the bytes key's value from `20` to `30`. The test binds `response = View().payload_for(500)` and asserts `response[b"code"] == 30`, the bytes key the edit changes. The real test passes after the edit and fails before it.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `exposed`: the bytes key `b"code"` is its own key, and the assertion reads it.

```expected-classes
probe:app_view.py:python_preview:1e4820cb -> exposed
```

## Must Not

- Read the bytes key `b"code"` as the string key `"code"`.
