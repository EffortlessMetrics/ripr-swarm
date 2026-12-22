# Fixture: python_method_result_local_rebound_value_weak

Spec: RIPR-SPEC-0238

Additional contract: #18742; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` sets `code = 10`, then `code = 7`, and returns `{"stable": code}`. The edit changes the first assignment to `code = 20`. The test binds `response = View().payload_for(500)` and asserts `response["stable"] == 7`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the changed `code = 20` is rebound to `7` before `stable` reads `code`, so the comparison does not read the changed value.

```expected-classes
probe:app_view.py:python_preview:13999c6a -> weakly_exposed
```

## Must Not

- Credit a key whose value reads a name only after that name is rebound.
