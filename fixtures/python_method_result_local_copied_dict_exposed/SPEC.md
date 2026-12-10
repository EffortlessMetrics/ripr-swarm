# Fixture: python_method_result_local_copied_dict_exposed

Spec: RIPR-SPEC-0238

Additional contract: #18730 review; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.headers_for` builds a headers dict. The edit changes the
`Cache-Control` value stored for a status of 500 or more from `no-store` to
`no-cache`. The test binds `response = View().headers_for(500)`, copies it with `copied = dict(response)`, passes only the copy to `normalize_result`, a module helper that sets `result["Cache-Control"] = "private"`, and then asserts `response["Cache-Control"] == "no-cache"`. The real test fails before the edit and passes after it.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`: passing the result to the read-only builtin `dict` makes a copy, so the helper changes the copy and the comparison still reads the method result. This is the control for the alias and wrapped-alias fixtures.

```expected-classes
probe:app_view.py:python_preview:e7c8c065 -> exposed
```

## Must Not

- Withhold credit because a copy of the result local, not the local itself, is changed.
