# Fixture: python_bound_receiver_field_store_wrapped_or_else_branch_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #19409; RIPR-SPEC-0108 (honesty corpus).

## Given

`Ledger.add` stores `self.total += (` / `amount * 3` / `)` over three lines
and returns `amount`; the edit changes the continuation line. `Ledger.take`
stores `self.total -= amount * 3` in the body of an `if` whose `else` returns
`self.total`, then returns `amount`; the edit changes the stored amount. Each
test asserts the method's return value equals the amount passed (once through
a result local, once inline). Neither returned value carries the store, so
both tests pass before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

Both findings stay `weakly_exposed`: the changed continuation line belongs to
a `self.total` store that no `return` reads, and the only `return` reading
`self.total` in `take` sits in the other branch of the store's `if`, so one
call never runs both.

```expected-classes
probe:app_ledger.py:python_preview:f8c2bd46 -> weakly_exposed
probe:app_ledger.py:python_preview:293922d0 -> weakly_exposed
```

## Must Not

- Credit a return-value assertion for a wrapped field store the return does
  not read.
- Credit a return-value assertion for a field read in the other branch of the
  store's `if`.
- Infer a runtime mutation result from static evidence.
