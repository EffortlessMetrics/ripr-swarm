# Fixture: python_uncredited_bool_assert_off_boundary (repair card kept when no test reaches the boundary)

Spec: RIPR-SPEC-0028

## Given

The positive control for `python_uncredited_bool_assert_on_boundary` (#17344).
The same `exactly_n` edit (`if n < 0:` -> `if n < -1:`) and the same
`self.assertFalse(exactly_n(..., -5))` assertions, but `-5` takes the same
branch before and after the edit, so no related test runs the input that
splits the two versions.

## When

`ripr check` analyzes the diff against the Python preview adapter.

## Then

The finding stays `weakly_exposed` and keeps its Python repair card, missing
discriminator and suggested test file. No `uncredited_boundary_assertion`
evidence is emitted, because no asserted call sits on the changed boundary.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_sequences.py:python_preview:df7d3754 -> weakly_exposed
```

## Must Not

- Withhold the repair card because some uncredited truthiness assertion exists.
- Credit `exposed` from the uncredited `assertFalse`.
