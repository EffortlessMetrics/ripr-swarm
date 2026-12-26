# Fixture: python_method_result_local_later_int_store_weak

Spec: RIPR-SPEC-0238

Additional contract: #19801; RIPR-SPEC-0108 (honesty corpus).

## Given

`View.build` binds `r = {}`, stores `r[16] = [7, 8]` (the edit changes `[8, 7]` to `[7, 8]`), then stores `r[16] = [9]` and returns `r`. The test binds `response = View().build()` and asserts `response[16] == [9]`. The real test passes before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the later integer-key store replaces the changed value before the return.

```expected-classes
probe:app_view.py:python_preview:f87c2cf1 -> weakly_exposed
```

## Must Not

- Credit an integer key that a later unconditional store into the same name replaces.
