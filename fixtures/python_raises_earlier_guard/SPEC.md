# Fixture: python_raises_earlier_guard

Spec: RIPR-SPEC-0224

## Given

`total(a, b)` raises `TypeError("Expected an int")` from an argument guard BEFORE the changed line.
`test_wrong_type` pins that raise with `pytest.raises(TypeError, match=...)`; the only test that runs
the changed line is the smoke assertion `assert total(1, 2)` (#17974).

## When

The diff changes `scaled = result * 2` to `scaled = result * 3`.

## Then

One `weakly_exposed` finding. Every line from the changed line to the owner's end is a simple non-raising
shape (assignment of names, `return` of a name), so the exception observer is not applicable and the smoke assertion is the strongest relevant oracle.
Both tests pass before and after the edit.

## Must Not

- Credit an exception observer when only simple non-raising lines follow the change (a later call,
  subscript, division, `raise` or `assert` would keep it; the check is textual).
- Claim runtime mutation adequacy.
