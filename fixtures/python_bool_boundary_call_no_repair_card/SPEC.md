# Fixture: python_bool_boundary_call_no_repair_card (no repair card when a truthiness assertion already calls the split input)

Spec: RIPR-SPEC-0028

## Given

`at_least` changes `if n < 2:` to `if n < 3:`. The unittest suite calls it
twice: `self.assertFalse(at_least([], 1))` and
`self.assertTrue(at_least([1, 2], 2))`. `at_least` is not provably
bool-returning, so both `assertTrue`/`assertFalse` assertions stay
`smoke_only` (#13620). At `n = 2` the old comparison is false and the new one
true, so `test_boundary` already passes an input the edit treats differently.

## When

`cargo xtask fixtures python_bool_boundary_call_no_repair_card`

## Then

The finding stays `weakly_exposed` with the `smoke_only` oracle. It carries an
`uncredited_bool_boundary_call:` evidence line naming `test_boundary`, leads
its missing list with the disclosed limitation, and names no missing
discriminator, suggested test, verify command or Python repair card (#17344).

## Must Not

- Credit `assertTrue` on a non-bool owner as an exact pin (#13620 stays).
- Emit a ready Python repair card, a suggested test or a verify command that
  sends the user to write the boundary assertion the suite may already make.
- Run any Python runtime; static preview evidence only.

The positive control is `python_bool_boundary_call_off_boundary_card`.
