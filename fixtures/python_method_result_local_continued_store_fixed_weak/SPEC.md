# Fixture: python_method_result_local_continued_store_fixed_weak

Spec: RIPR-SPEC-0238

Additional contract: #19558; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.build` sets `mode = "strict"` and stores a fixed literal into
`out["policy"]` across parentheses continuation lines. The edit changes `mode`
to `"loose"` but does not change the stored policy value. The test asserts
`response["policy"] == "fixed"`. pytest passes on both versions.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the assertion reads `policy`, but the
changed `mode` does not feed that store.

```expected-classes
probe:app_view.py:python_preview:2f181d33 -> weakly_exposed
```

## Must Not

- Credit `policy` from a continuation-only mention of `mode` in a comment or an
  unrelated later store.