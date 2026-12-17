# Fixture: python_method_result_local_nested_tuple_alias_weak

Spec: RIPR-SPEC-0238

Additional contract: #18730 review; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.headers_for` builds a headers dict. The edit changes the
`Cache-Control` value stored for a status of 500 or more from `no-store` to
`no-cache`. The test binds `response = View().headers_for(500)`. The test binds `(alias,), marker = (response,), 0`, so `alias` is the same dict as `response`, passes `alias` to `normalize_result`, a module helper that sets `result["Cache-Control"] = "private"`, and then asserts `response["Cache-Control"] == "private"`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the helper changes the result through an alias bound by nested tuple unpacking, which ripr does not trace.

```expected-classes
probe:app_view.py:python_preview:e7c8c065 -> weakly_exposed
```

## Must Not

- Credit a result local that nested tuple unpacking binds to another name.
