# Fixture: python_method_result_local_other_key_weak

Spec: RIPR-SPEC-0238

Additional contract: #17865; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.headers_for` builds a headers dict. The edit changes the
`Cache-Control` value stored for a status of 500 or more. The test binds
`response = View().headers_for(500)` and asserts only
`response["Content-Type"]`, a key the changed line does not write.
The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the assertion reads the result local through a key the change does not
write.

```expected-classes
probe:app_view.py:python_preview:e7c8c065 -> weakly_exposed
```

## Must Not

- Credit a result local whose assertion reads only another key, index or
  attribute.
