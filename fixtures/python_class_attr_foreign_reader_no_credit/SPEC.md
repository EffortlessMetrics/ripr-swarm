# Fixture: python_class_attr_foreign_reader_no_credit

Spec: RIPR-SPEC-0238

## Given

Issue #18854. `Monthly.RATE` changes from `3` to `4`, and only
`Monthly.total` reads it. The related test builds `Monthly()` and checks
`label()`, then asserts `Cart().total() == 0`, a different class's
`total`:

```python
plan = Monthly()
assert plan.label() == "monthly"
assert Cart().total() == 0
```

## When

```bash
cargo xtask fixtures python_class_attr_foreign_reader_no_credit
```

## Then

No assertion reads `RATE` or runs `Monthly.total`, so pytest passes on both
versions. The class-attribute reader rule counts `.total` only on an
instance of `Monthly`, and the finding reads `weakly_exposed`.
Its repair card names the owner's `label()` check as another behavior's
assertion that was passed over, so the card is never delegated.

```expected-classes
probe:rates.py:python_preview:5a755fcb -> weakly_exposed
```

## Must Not

- Credit a class-attribute edit through a same-named method of another
  class.
- Use mutation-runtime outcome vocabulary.
