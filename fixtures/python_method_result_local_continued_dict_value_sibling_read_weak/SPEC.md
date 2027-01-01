# Fixture: python_method_result_local_continued_dict_value_sibling_read_weak

Spec: RIPR-SPEC-0238

Additional contract: #19558 (review of #19881); RIPR-SPEC-0108 (honesty corpus).

## Given

`View.build` sets `mode = "strict"` and returns a dict display whose
`"policy"` value is a fixed literal wrapped in parentheses over continuation
lines. A later entry of the same display, `"other": mode`, reads the changed
name. The edit changes `mode` to `"loose"`. The test asserts
`response["policy"] == "fixed"`. pytest passes on both versions.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the wrapped `policy` value ends at its own
closing parenthesis, so the read of `mode` belongs to `other`, which the
assertion does not read.

```expected-classes
probe:app_view.py:python_preview:2f181d33 -> weakly_exposed
```

## Must Not

- Read a wrapped display value past its own closing bracket into a later
  entry of the same display.