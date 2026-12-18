# Fixture: python_bound_receiver_field_mutating_call_unreturned_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #19495; RIPR-SPEC-0108 (honesty corpus).

## Given

`Ledger.add` calls `self.log.append(amount * 2)` and returns `amount`. The edit
doubles the appended amount. The test binds `added = ledger.add(3)` on a
`Ledger()` receiver and asserts `added == 3`. The real test passes before and
after the edit: the returned value does not carry the field.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: a bare call of a mutating method on
`self.log` writes into that field like a store, and no `return` or `yield` of
the owner reads `self.log`, so the changed value cannot reach the result.

```expected-classes
probe:app_ledger.py:python_preview:ac18b744 -> weakly_exposed
```

## Must Not

- Credit a return-value assertion for a mutating call on a field the result does not carry.
- Infer a runtime mutation result from static evidence.
