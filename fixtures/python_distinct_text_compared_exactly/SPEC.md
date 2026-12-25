# Fixture: python_distinct_text_compared_exactly

Spec: RIPR-SPEC-0028

Additional contract: #21345.

## Given

`_reason` returns a fixed text two calls below `make`, and `_check` puts it in
an exception. The test compares the whole message with `==`, and the text is
in its `parametrize` rows. The test fails on the original line and passes on
the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `exposed`: the text stands on the changed line and nowhere
else in the project, so the comparison can hold only when that line ran, and
fails once the text is gone.

```expected-classes
probe:app_names.py:python_preview:v1-3f7ba189 -> exposed
```

## Must Not

- Report the change as a gap.
- Credit the condition above the text, which the comparison does not settle.
- Credit a text that another string of the project, or the test itself, can
  supply.
- Infer a runtime mutation result from static evidence.
