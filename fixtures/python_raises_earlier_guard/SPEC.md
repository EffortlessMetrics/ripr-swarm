# Fixture: python_raises_earlier_guard

Spec: RIPR-SPEC-0224

## Given

`total(a, b)` raises `TypeError("Expected an int")` from an argument guard BEFORE the changed line.
`test_wrong_type` pins that raise with `pytest.raises(TypeError, match=...)`; the only test that runs
the changed line is the smoke assertion `assert total(1, 2)` (#17974).

## When

The diff changes `scaled = result * 2` to `scaled = result * 3`.

## Then

One `weakly_exposed` finding. No `raise` or `assert` sits at or after the changed line, so the
exception observer is not applicable and the smoke assertion is the strongest relevant oracle.
Both tests pass before and after the edit.

## Must Not

- Credit an exception observer for a line no raise can follow.
- Claim runtime mutation adequacy.
