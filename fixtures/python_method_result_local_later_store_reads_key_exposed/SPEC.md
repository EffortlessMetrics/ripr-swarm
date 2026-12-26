# Fixture: python_method_result_local_later_store_reads_key_exposed

Spec: RIPR-SPEC-0238

Additional contract: #19801; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.build` binds `r = {'k': [7, 8]}` (the edit changes `[8, 7]` to `[7, 8]`), then stores `r['k'] = r['k'] + [9]` and returns `r`. The test binds `response = View().build()` and asserts `response['k'] == [7, 8, 9]`. The later store reads the changed value, so the real test passes after the edit and fails before it (`[8, 7, 9]`).

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `exposed`: a later store whose value reads the name carries the changed value forward, so it does not replace the key.

```expected-classes
probe:app_view.py:python_preview:05e3e252 -> exposed
```

## Must Not

- Withhold credit because a later store reads and extends the changed key.
