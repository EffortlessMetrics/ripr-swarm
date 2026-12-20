# Fixture: python_protocol_entry_both_sides_relational

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`Ver.__hash__` returns `hash(self._parts)`. The only test binds `v = Ver("1.0")` and asserts `hash(v) == hash(Ver("1.0"))`. The shape comes from pypa/packaging `version.py` (Python idiom sweep, #17849).

## When

`__hash__` changes to `hash(self._parts) + 1`. Both sides of the assertion run the changed method, so the shift cancels out and the test passes before and after the edit.

## Then

One `weakly_exposed` finding with a `relational_check` oracle. `hash(x)` runs `type(x).__hash__`, and both operands place a `Ver` instance in the builtin's argument, so the comparison relates the owner to itself.

The finding carries one Python repair card with `unknown` alignment and reason `no_strong_oracle`, pinned in the per-fixture repair-card inventory (`gap_decision_ledger/tests/python_repair_card_inventory.rs`). The literal-expectation control keeps its `exposed` verdict and carries no card.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:src_verlib___init__.py:python_preview:ff429530 -> weakly_exposed
```

## Must Not

Report the edit as `exposed`. Before #17849 the inline `hash(Ver("1.0"))` was credited as an exact observation of the owner's protocol entry and the other operand was not read as running the owner too.
