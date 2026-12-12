# Fixture: python_method_result_side_effect_only_no_exposed_credit

Spec: RIPR-SPEC-0238

## Given

`Ledger.add(amount)` adds to `self.total` and returns `amount`. The diff
changes only the field write (`self.total += amount` to
`self.total += amount * 2`). The unittest binds `added = ledger.add(3)` on a
receiver built by the alternate constructor `Ledger.start()` and asserts
`self.assertEqual(3, added)`. The
returned value does not depend on the changed line; real `pytest` passes
before and after the edit.

## When

`cargo xtask fixtures python_method_result_side_effect_only_no_exposed_credit`

## Then

The finding stays `weakly_exposed`: the owner-result branch reads the
returned value, and a changed field write is not a channel of that value
(#18849).

```expected-classes
probe:src_ledger.py:python_preview:15a38de3 -> weakly_exposed
```

## Must Not

Credit `strong_oracle_observes_owner_method_result` for a changed line whose
effect is a write the result does not carry.
