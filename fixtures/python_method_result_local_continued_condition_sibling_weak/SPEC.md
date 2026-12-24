# Fixture: python_method_result_local_continued_condition_sibling_weak

Spec: RIPR-SPEC-0238

Additional contract: #19558; RIPR-SPEC-0108 (honesty corpus).

## Given

Same owner and edit as `python_method_result_local_continued_condition_exposed`.
The test binds `response = View().build(500)` but asserts only
`response["stable"] == 1`, a key the branches never write. pytest passes on
both versions.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the assertion does not read `tier`.

```expected-classes
probe:app_view.py:python_preview:2073549c -> weakly_exposed
```

## Must Not

- Credit a read of `stable` when only `tier` depends on the changed condition.