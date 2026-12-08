# Fixture: python_bool_boundary_call_computed_argument_no_card (no repair card when a truthiness assertion passes the changed comparison a computed input)

Spec: RIPR-SPEC-0028

## Given

`valid_len(label: str) -> bool` changes `return len(label) <= 63` to
`return len(label) <= 64`. The pytest suite asserts
`assert valid_len(make_label(63))` and `assert not valid_len(make_label(64))`.
The argument is a helper call static evidence cannot evaluate, so neither
the #9542 bare-bool credit nor the split reading applies: whether the input
crosses the changed boundary is unknown, and the test may already catch the
edit.

## When

`cargo xtask fixtures python_bool_boundary_call_computed_argument_no_card`

## Then

The finding stays `weakly_exposed` with the `smoke_only` oracle. It carries an
`unread_bool_boundary_call:` evidence line naming `test_valid_len`, leads its
missing list with the disclosed limitation (a computed `label` the changed
comparison reads), and names no missing discriminator, suggested test, verify
command or Python repair card (#17344).

## Must Not

- Credit the truthiness assertion with a computed argument as an exact pin.
- Emit a ready Python repair card, a suggested test or a verify command.
- Run any Python runtime; static preview evidence only.

The positive control is `python_bool_boundary_call_len_off_boundary_card`.
