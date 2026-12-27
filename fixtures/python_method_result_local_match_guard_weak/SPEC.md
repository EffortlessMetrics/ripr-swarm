# Fixture: python_method_result_local_match_guard_weak

Spec: RIPR-SPEC-0238

Additional contract: #18742; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.headers_for` builds a headers dict. The edit changes the `Cache-Control` value stored for a status of 500 or more from `no-store` to `no-cache`. The test binds `response = View().headers_for(500)`, passes it to `normalize_result` (which sets `result["Cache-Control"] = "private"`) inside a `match` case guard, and asserts `response["Cache-Control"] == "private"`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the helper in the case guard changes the result, and ripr does not trace match guards.

```expected-classes
probe:app_view.py:python_preview:e7c8c065 -> weakly_exposed
```

## Must Not

- Credit a result local that a match-case guard may change.
