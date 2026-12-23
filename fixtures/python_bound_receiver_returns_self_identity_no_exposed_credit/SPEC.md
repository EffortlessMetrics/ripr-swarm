# Fixture: python_bound_receiver_returns_self_identity_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #19495 item 2; RIPR-SPEC-0108 (honesty corpus).

## Given

`Ledger.add` stores `self.total += amount * 2` and returns `self`. The edit
doubles the stored amount. The test binds `returned = ledger.add(3)` on a
`Ledger()` receiver and asserts `returned == ledger`. The real test passes
before and after the edit: the returned value is the receiver itself, and
the assertion never reads `total`.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding stays `weakly_exposed`: only the returned `self` carries the
stored field, so the bound-receiver branch credits only an assertion that
reads `.total` from the result, and this one compares the receiver with
itself.

```expected-classes
probe:app_ledger.py:python_preview:e5d17c53 -> weakly_exposed
```

## Must Not

- Credit a comparison of a returned receiver with itself as an observation
  of a changed field store.
- Infer a runtime mutation result from static evidence.
