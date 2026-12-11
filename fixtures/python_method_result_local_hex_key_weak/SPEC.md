# Fixture: python_method_result_local_hex_key_weak

Spec: RIPR-SPEC-0238

Additional contract: #18730 review; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` returns `{0x10: 10, "0x10": 7}`. The edit changes the value of the integer key `0x10` from `10` to `20`. The test binds `response = View().payload_for(500)` and asserts only `response["0x10"] == 7`, the string key the edit does not change. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the integer key `0x10` and the string key `"0x10"` are different keys, so the comparison does not read the changed value.

```expected-classes
probe:app_view.py:python_preview:a2009f6c -> weakly_exposed
```

## Must Not

- Credit a string-key read for a change to the integer key it spells.
