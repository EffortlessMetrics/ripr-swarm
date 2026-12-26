# Fixture: python_method_result_local_nested_member_sibling_weak

Spec: RIPR-SPEC-0238

Additional contract: #19685; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.payload_for` returns `{"outer": {"a": 2, "b": 5}, "s": [7]}`. The
edit changes the nested `"a"` from `1` to `2`. The test binds
`response = View().payload_for(2)` and asserts
`response["outer"]["b"] == 5`, a sibling member the edit does not
change. pytest passes on both versions.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the assertion reads the changed
`outer` value only through its unchanged member `b`.

```expected-classes
probe:app_view.py:python_preview:a65a0770 -> weakly_exposed
```

## Must Not

- Credit a read below a changed key through a member the changed line does
  not re-value.
- Use mutation-runtime outcome vocabulary.
