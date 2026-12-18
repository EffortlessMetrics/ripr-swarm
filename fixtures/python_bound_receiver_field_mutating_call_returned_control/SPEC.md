# Fixture: python_bound_receiver_field_mutating_call_returned_control

Spec: RIPR-SPEC-0238

Additional contract: #19495; RIPR-SPEC-0108 (honesty corpus).

## Given

`Ledger.add` calls `self.log.append(amount * 2)` and returns `self.log`. The
edit doubles the appended amount. The test binds `added = ledger.add(3)` on a
`Ledger()` receiver and asserts `added == [6]`. The real test fails before the
edit (`[3]`) and passes after it.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `exposed`: the owner returns the field the mutating call
writes, so the bound-receiver assertion reads the changed value.

```expected-classes
probe:app_ledger.py:python_preview:ac18b744 -> exposed
```

## Must Not

- Withhold credit when the returned value is the field the changed call writes.
- Infer a runtime mutation result from static evidence.
