# Fixture: python_method_result_local_nested_member_changed_exposed

Spec: RIPR-SPEC-0238

Additional contract: #19685; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` returns `{"outer": {"a": 2, "b": 5}, "s": [7]}`. The
edit changes the nested `"a"` from `1` to `2`. The test binds
`response = View().payload_for(2)` and asserts
`response["outer"]["a"] == 2`, the member the edit changes. pytest
passes on the new version and fails on the old one.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `exposed`: the assertion reads the re-valued member
`a` below the changed key `outer`.

```expected-classes
probe:app_view.py:python_preview:a65a0770 -> exposed
```

## Must Not

- Withhold credit from a read of the re-valued member itself.
- Use mutation-runtime outcome vocabulary.
