# Fixture: python_bound_receiver_field_store_guard_clause_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #19409; RIPR-SPEC-0108 (honesty corpus).

## Given

`Ledger.add` opens with a guard clause, `return self.total`, then stores
`self.total += amount * 3` and returns `amount`. The edit changes the stored
amount. The test binds `added = ledger.add(3)` on a `Ledger()` receiver and
asserts `added == 3`. The guard clause reads `self.total` before the store in
source order, so the stored value never reaches it; the test passes before and
after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: the only `return` that reads
`self.total` precedes the store and shares no loop with it, so the changed
store cannot reach the returned value.

```expected-classes
probe:app_ledger.py:python_preview:28116807 -> weakly_exposed
```

## Must Not

- Credit a return-value assertion for a field read that precedes the store.
- Infer a runtime mutation result from static evidence.
