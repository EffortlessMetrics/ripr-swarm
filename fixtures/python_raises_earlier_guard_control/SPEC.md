# Fixture: python_raises_earlier_guard_control

Spec: RIPR-SPEC-0224

## Given

The same owner and diff as `python_raises_earlier_guard`, but `test_ok` pins the value with
`assert total(1, 2) == 9` (#17974).

## When

The diff changes `scaled = result * 2` to `scaled = result * 3`.

## Then

The finding stays `exposed`: the exact-value assertion fails after the edit.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:8b05c305 -> exposed
```

## Must Not

- Withhold `exposed` from a value that an exact assertion pins.
- Claim runtime mutation adequacy.
