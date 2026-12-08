# Fixture: python_bool_boundary_call_len_off_boundary_card (positive control: readable `len()` inputs off the changed boundary keep the repair card)

Spec: RIPR-SPEC-0028

## Given

`valid_len(label: str) -> bool` changes `return len(label) <= 63` to
`return len(label) <= 64`. The pytest suite asserts
`assert valid_len("a" * 10)` and `assert not valid_len("a" * 100)`. Both
lengths are readable (10 and 100) and give the old and the new comparison the
same value, so no related call reaches the changed boundary.

## When

`cargo xtask fixtures python_bool_boundary_call_len_off_boundary_card`

## Then

The finding stays `weakly_exposed` and keeps its suggested test, verify
command and Python repair card. The #17344 rule withholds the card only when
a truthiness assertion's owner call splits the changed comparison
(`python_bool_boundary_call_len_repeat_no_card`) or passes it an input static
evidence cannot read (`python_bool_boundary_call_computed_argument_no_card`).

## Must Not

- Withhold the repair card because some truthiness assertion exists.
- Credit the bare `assert` with a computed argument as an exact pin.
