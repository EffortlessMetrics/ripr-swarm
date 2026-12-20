# Fixture: python_method_result_local_duplicate_key_weak

Spec: RIPR-SPEC-0238

Additional contract: #19801; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.build` returns `{'k': [7, 8], 'k': [1]}`; the edit changes the first `'k'` value from `[8, 7]` to `[7, 8]`. The test binds `response = View().build()` and asserts `response['k'] == [1]`. A later duplicate key in the same dict display wins, so both versions return `{'k': [1]}` and the real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the changed key is replaced by the later duplicate key in the same display, so the comparison does not read a value the edit changed.

```expected-classes
probe:app_view.py:python_preview:08072677 -> weakly_exposed
```

## Must Not

- Credit a key that a later duplicate key in the same display replaces.
