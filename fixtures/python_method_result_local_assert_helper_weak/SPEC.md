# Fixture: python_method_result_local_assert_helper_weak

Spec: RIPR-SPEC-0238

Additional contract: #17865; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.headers_for` builds a headers dict. The edit changes the
`Cache-Control` value stored for a status of 500 or more from `no-store` to
`no-cache`. The test binds `response = View().headers_for(500)`, then runs
`assert normalize_result(response)`, a module helper that sets
`result["Cache-Control"] = "private"` and returns `True`, and then asserts
`response["Cache-Control"] == "private"`.
The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the local reaches an arbitrary helper
inside an earlier assertion, which may rewrite it, so the later comparison no
longer reads the method result.

```expected-classes
probe:app_view.py:python_preview:e7c8c065 -> weakly_exposed
```

## Must Not

- Credit a result local that an `assert helper(local)` line passes to a
  helper before the observed comparison.
