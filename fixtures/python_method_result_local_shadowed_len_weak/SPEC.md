# Fixture: python_method_result_local_shadowed_len_weak

Spec: RIPR-SPEC-0238

Additional contract: #18706; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.headers_for` builds a headers dict. The edit changes the
`Cache-Control` value stored for a status of 500 or more from `no-store` to
`no-cache`. The test binds `response = View().headers_for(500)`. The test module defines its own `len(result)`, which sets `result["Cache-Control"] = "private"` and returns 1. The test runs `assert len(response) == 1`, then asserts `response["Cache-Control"] == "private"`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: `len` here is the module's own helper, not the builtin, so it may rewrite the local before the later comparison.

```expected-classes
probe:app_view.py:python_preview:e7c8c065 -> weakly_exposed
```

## Must Not

- Trust a read-only builtin name that the test module rebinds.
