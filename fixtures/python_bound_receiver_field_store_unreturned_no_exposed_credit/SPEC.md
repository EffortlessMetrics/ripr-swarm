# Fixture: python_bound_receiver_field_store_unreturned_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #19409; RIPR-SPEC-0108 (honesty corpus).

## Given

`Ledger.add` stores `self.total += amount * 2` and returns `amount`. The edit
doubles the stored amount. The test binds `added = ledger.add(3)` on a
`Ledger()` receiver and asserts `added == 3`. The real test passes before and
after the edit: the returned value does not carry the field.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the bound-receiver branch reads the
method's return value, and no `return` or `yield` of the owner reads
`self.total`, so the changed store cannot reach it.

```expected-classes
probe:app_ledger.py:python_preview:e5d17c53 -> weakly_exposed
```

## Must Not

- Credit a return-value assertion for a field store the result does not carry.
- Infer a runtime mutation result from static evidence.
