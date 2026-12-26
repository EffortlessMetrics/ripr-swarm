# Fixture: python_method_result_local_decimal_key_exposed

Spec: RIPR-SPEC-0238

Additional contract: #19558; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.build` returns `{16: [7, 8], 17: [1]}`. The edit changes the value
of the integer key `16` from `[8, 7]` to `[7, 8]`. The test binds
`response = View().build()` and asserts `response[16] == [7, 8]`, the integer key the edit re-values. pytest passes on the new version and fails on the old one.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `exposed`: the changed line writes the integer key `16`, and the assertion reads `response[16]`.

```expected-classes
probe:app_view.py:python_preview:500f3bf6 -> exposed
```

## Must Not

- Leave a read of the re-valued integer key uncredited because the display spells the key without quotes.
- Use mutation-runtime outcome vocabulary.
