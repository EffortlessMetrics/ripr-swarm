# Fixture: python_method_result_local_continued_condition_exposed

Spec: RIPR-SPEC-0238

Additional contract: #19558.

## Given

`View.build` wraps a status check across two lines (`if (status >= 500` /
`):`) and stores under `out["tier"]` only in the `if` branch (the `else`
updates `stable` only). The edit tightens the threshold from `status > 500` to
`status >= 500`. The test binds `response = View().build(500)` and asserts
`response["tier"] == "hot"`, the branch the changed condition now takes at 500.
pytest passes on the new version and fails on the old one.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding reads `exposed`: the changed condition header selects the `tier`
stores in its branches, and the assertion reads `response["tier"]`.

```expected-classes
probe:app_view.py:python_preview:2073549c -> exposed
```

## Must Not

- Stop branch-store selection at the header's `):` continuation line.
- Use mutation-runtime outcome vocabulary.