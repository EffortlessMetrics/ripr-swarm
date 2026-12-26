# Fixture: python_bound_receiver_field_store_returned_control

Spec: RIPR-SPEC-0238

Additional contract: #19409; RIPR-SPEC-0108 (honesty corpus).

## Given

`Ledger.add` stores `self.total += amount * 2` and returns `self.total`. The
edit doubles the stored amount. The test binds `added = ledger.add(3)` on a
`Ledger()` receiver and asserts `added == 6`. The real test fails on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed` through the bound-receiver branch: the owner reads
`self.total` in its return, so the returned value carries the changed store.

```expected-classes
probe:app_ledger.py:python_preview:e5d17c53 -> exposed
```

## Must Not

- Withhold credit from a store the returned value reads.
- Infer a runtime mutation result from static evidence.
