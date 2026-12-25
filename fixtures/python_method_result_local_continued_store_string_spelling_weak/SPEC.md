# Fixture: python_method_result_local_continued_store_string_spelling_weak

Spec: RIPR-SPEC-0238

Additional contract: #19558 (review of #19881); RIPR-SPEC-0108 (honesty corpus).

## Given

`View.build` sets `mode = "strict"` and stores the string literal `"mode"`
into `out["policy"]` across parentheses continuation lines. The literal spells
the changed name but reads nothing. The edit changes `mode` to `"loose"`. The
test asserts `response["policy"] == "mode"`. pytest passes on both versions.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the continuation line holds a string
literal, not a load of the local `mode`.

```expected-classes
probe:app_view.py:python_preview:2f181d33 -> weakly_exposed
```

## Must Not

- Count the changed name inside a string literal on a continuation line as a
  read of the local.