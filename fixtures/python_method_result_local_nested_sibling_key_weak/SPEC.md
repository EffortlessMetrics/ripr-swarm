# Fixture: python_method_result_local_nested_sibling_key_weak

Spec: RIPR-SPEC-0238

Additional contract: #18920 review; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` returns `{"outer": {"stable": 10}, "stable": [7]}`. The edit changes the nested value `outer["stable"]` from `10` to `20`. The test binds `response = View().payload_for(500)` and asserts only `response["stable"] == [7]`, the top-level key of the same name, which the edit does not change. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the edit writes into the value of the top-level key `outer`, so a read of the top-level `stable` does not observe it.

```expected-classes
probe:app_view.py:python_preview:f22ef4d2 -> weakly_exposed
```

## Must Not

- Credit a read of an unchanged top-level key for a change to a nested key of the same name.
