# Fixture: python_method_result_local_builtin_len_exposed

Spec: RIPR-SPEC-0238

Additional contract: #18706; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.headers_for` builds a headers dict. The edit changes the
`Cache-Control` value stored for a status of 500 or more from `no-store` to
`no-cache`. The test binds `response = View().headers_for(500)`. The test runs `assert len(response) == 2` with the builtin `len`, then asserts `response["Cache-Control"] == "no-cache"`. The real test fails before the edit and passes after it.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`: the builtin `len` cannot change the local, and the later comparison reads the changed key.

```expected-classes
probe:app_view.py:python_preview:e7c8c065 -> exposed
```

## Must Not

- Withhold credit from a result local that only the real builtin `len` reads.
