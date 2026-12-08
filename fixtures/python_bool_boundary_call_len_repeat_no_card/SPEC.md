# Fixture: python_bool_boundary_call_len_repeat_no_card (no repair card when a truthiness assertion's repeated-string argument splits a `len()` boundary)

Spec: RIPR-SPEC-0028

## Given

`valid_len(label: str) -> bool` changes `return len(label) <= 63` to
`return len(label) <= 64` (the shape of kjd/idna `valid_label_length`). The
unittest suite asserts `self.assertTrue(valid_len("a" * 63))` and
`self.assertFalse(valid_len("a" * 64))`. The #9542 bare-bool credit reads only
literal arguments, so both assertions stay `smoke_only`. `len("a" * 64)` is
64, which the old comparison rejects and the new one accepts, so
`test_valid_len` already passes an input the edit treats differently.

## When

`cargo xtask fixtures python_bool_boundary_call_len_repeat_no_card`

## Then

The finding stays `weakly_exposed` with the `smoke_only` oracle. It carries an
`uncredited_bool_boundary_call:` evidence line naming `test_valid_len`, leads
its missing list with the disclosed limitation, and names no missing
discriminator, suggested test, verify command or Python repair card (#17344).

## Must Not

- Credit `assertTrue`/`assertFalse` with a computed argument as an exact pin
  (the #9542 literal-argument rule stays).
- Emit a ready Python repair card, a suggested test or a verify command that
  sends the user to write the boundary assertion the suite already makes.
- Run any Python runtime; static preview evidence only.

The positive control is `python_bool_boundary_call_len_off_boundary_card`.
