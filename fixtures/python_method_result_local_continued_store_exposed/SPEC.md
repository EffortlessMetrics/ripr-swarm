# Fixture: python_method_result_local_continued_store_exposed

Spec: RIPR-SPEC-0238

Additional contract: #19558.

## Given

`View.build` sets `mode = "strict"` and stores it into `out["policy"]` across
parentheses continuation lines. The edit changes `mode` to `"loose"`. The test
binds `response = View().build()` and asserts `response["policy"] == "strict"`.
pytest passes on the old version and fails on the new one.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `exposed`: the changed `mode` flows into `policy`, and the
assertion reads `response["policy"]`.

```expected-classes
probe:app_view.py:python_preview:2f181d33 -> exposed
```

## Must Not

- Miss the `mode` read because the store's value continues on the next line.