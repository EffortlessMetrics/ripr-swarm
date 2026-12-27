# Fixture: python_method_result_local_overwritten_branch_weak

Spec: RIPR-SPEC-0238

Additional contract: #18742; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.headers_for` stores `Cache-Control` in both branches of `if status > 500:`, then stores `headers["Cache-Control"] = "private"` unconditionally before `return headers`. The edit changes the condition to `status >= 500`. The test binds `response = View().headers_for(500)` and asserts `response["Cache-Control"] == "private"`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the unconditional store after the branches overwrites both branch values, so the comparison does not read a value the changed condition picks.

```expected-classes
probe:app_view.py:python_preview:fc7a0995 -> weakly_exposed
```

## Must Not

- Credit a key that an unconditional later store overwrites.
