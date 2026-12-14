# Fixture: python_swallowed_assert

Spec: RIPR-SPEC-0238

## Given

Three tests whose only exact-value assertion cannot notice a wrong return value:
one under `contextlib.suppress(AssertionError)`, one under
`pytest.raises(AssertionError)` and one after the statement that raises inside
`pytest.raises(ZeroDivisionError)` (#17971). All three pass on the old and the new code.

## When

Each owner's return changes from `x * 3` to `x * 4`. The fixture input is the
after-edit tree.

## Then

Each changed owner is `weakly_exposed`, never `exposed`.

Each finding carries a Python repair card (pinned in
`python_repair_card_inventory.rs`): two read `no_family_relevant_assertion`
(`FamilySelection`, 2) and one reads `no_strong_oracle` (`NoStrongOracle`, 1),
because no strong exact-value assertion is left for any owner.

(Classes are checked against `expected/check.json` by `check-fixture-contracts`.)

```expected-classes
probe:swallow_fees.py:python_preview:905bcb94 -> weakly_exposed
probe:swallow_fees.py:python_preview:b859d032 -> weakly_exposed
probe:swallow_fees.py:python_preview:2c311569 -> weakly_exposed
```

## Must Not

Credit an assertion that is swallowed, required to fail, or never reached as a
strong exact-value oracle. RIPR-SPEC-0108 enforces the finding count and class
independently of the generated goldens.
