# Fixture: python_method_result_local_continued_store_replaced_weak

Spec: RIPR-SPEC-0238

Additional contract: #19558 (review of #19881); RIPR-SPEC-0108 (honesty corpus).

## Given

`View.build` sets `mode = "strict"`, stores `mode` into `out["policy"]`
across parentheses continuation lines, and then replaces that key with the
fixed literal `"fixed"` on every path before returning. The edit changes
`mode` to `"loose"`. The test asserts `response["policy"] == "fixed"`. pytest
passes on both versions.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the wrapped store reads `mode`, but a
later plain store into the same key replaces it before the owner returns.

```expected-classes
probe:app_view.py:python_preview:2f181d33 -> weakly_exposed
```

## Must Not

- Credit a wrapped store that a later unconditional plain store into the
  same key replaces before any exit.