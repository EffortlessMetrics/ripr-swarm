# Fixture: python_uncredited_bool_assert_on_boundary (no repair card for a gap an existing test may already catch)

Spec: RIPR-SPEC-0028

## Given

A changed relational predicate in `exactly_n` (`if n < 0:` -> `if n < -1:`,
reduced from more-itertools, #17344). Only `n == -1` takes a different branch
before and after the edit. The related unittest test `test_false` calls
`exactly_n([True], -1)` and `exactly_n([], -1)` inside `self.assertFalse(...)`,
so it runs exactly that input and fails on the edit.

`exactly_n` is not provably `bool`-returning, so `assertFalse` stays an
uncredited smoke assertion (#13620): static evidence cannot read it as an exact
check.

## When

`ripr check` analyzes the diff against the Python preview adapter.

## Then

The finding stays `weakly_exposed` (the assertion is still not credited), but it
carries no repair card, no `missing_discriminator` and no suggested test file.
It discloses `uncredited_boundary_assertion: self.assertFalse(exactly_n([True],
-1)) (test_false)` and tells the user to run that test against the change
before adding another one.

The positive control is `python_uncredited_bool_assert_off_boundary`: the same
tests at `-5` take the same branch before and after the edit, and the repair
card stays.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_sequences.py:python_preview:df7d3754 -> weakly_exposed
```

## Must Not

- Offer a repair card, `ripr agent repair` start or pilot repair for this gap.
- Credit `exposed` from the uncredited `assertFalse`.
- Run any Python runtime; static preview evidence only.
