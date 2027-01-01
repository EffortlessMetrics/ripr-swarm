# Fixture: python_protocol_entry_literal_expectation_control

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

The same `Ver.__hash__` owner as `python_protocol_entry_both_sides_relational`. The test asserts `hash(Ver("1.0")) == hash(("1", "0"))`: the expected side hashes a tuple literal and never runs `Ver.__hash__`.

## When

`__hash__` changes to `hash(self._parts) + 1`. The assertion fails on the edit.

## Then

One `exposed` finding. Only one operand places a `Ver` instance in the builtin's argument, so the expectation is independent of the owner and the exact-value credit stays.

Expected class (checked against `expected/check.json` by `check-fixture-contracts`):

```expected-classes
probe:src_verlib___init__.py:python_preview:ff429530 -> exposed
```

## Must Not

Demote the assertion because the same builtin name appears on both sides.
