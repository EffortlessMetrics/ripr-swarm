# Fixture: python_method_result_local_tuple_rebind_weak

Spec: RIPR-SPEC-0238

Additional contract: #18730 review; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.headers_for` builds a headers dict. The edit changes the
`Cache-Control` value stored for a status of 500 or more from `no-store` to
`no-cache`. The test binds `response = View().headers_for(500)`. The test then rebinds `response, ignored = {"Cache-Control": "private"}, None` and asserts `response["Cache-Control"] == "private"`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the tuple assignment replaces the result local, so the comparison reads the test's own dict, not the method result.

```expected-classes
probe:app_view.py:python_preview:e7c8c065 -> weakly_exposed
```

## Must Not

- Credit a result local after a tuple assignment rebinds it.
