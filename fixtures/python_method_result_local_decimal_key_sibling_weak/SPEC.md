# Fixture: python_method_result_local_decimal_key_sibling_weak

Spec: RIPR-SPEC-0238

Additional contract: #19558; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.build` returns `{16: [7, 8], 17: [1]}`. The edit changes the value
of the integer key `16` from `[8, 7]` to `[7, 8]`. The test binds
`response = View().build()` and asserts `response[17] == [1]`, a sibling integer key the edit does not change. pytest passes on both versions.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the assertion reads only the unchanged key `17`.

```expected-classes
probe:app_view.py:python_preview:500f3bf6 -> weakly_exposed
```

## Must Not

- Credit a read of another integer key of the same display.
- Use mutation-runtime outcome vocabulary.
