# Fixture: python_method_result_local_nested_value_exposed

Spec: RIPR-SPEC-0238

Additional contract: #18920 review; RIPR-SPEC-0108 (honesty corpus).

## Given

The same owner and edit as `python_method_result_local_nested_sibling_key_weak`: the nested value `outer["stable"]` changes from `10` to `20`. The test asserts `response["outer"] == {"stable": 20}`, the top-level key that holds the changed nested value. The real test fails before the edit and passes after it.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `exposed`: the comparison reads the whole value of `outer`, which the edit changes.

```expected-classes
probe:app_view.py:python_preview:f22ef4d2 -> exposed
```

## Must Not

- Withhold credit from a read of the top-level key that holds the changed nested value.
