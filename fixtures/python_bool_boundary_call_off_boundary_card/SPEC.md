# Fixture: python_bool_boundary_call_off_boundary_card (positive control: truthiness calls off the changed boundary keep the repair card)

Spec: RIPR-SPEC-0028

## Given

`at_least` changes `if n < 2:` to `if n < 3:`. The pytest suite calls it
with `n = 1` and `n = 5` under `assert not`; both inputs give the old and the
new comparison the same value, so no related call reaches the changed
boundary.

## When

`cargo xtask fixtures python_bool_boundary_call_off_boundary_card`

## Then

The finding stays `weakly_exposed` with its missing boundary discriminator,
suggested test, verify command and Python repair card. The #17344 rule in
`python_bool_boundary_call_no_repair_card` withholds the card only when a
truthiness assertion's own owner call splits the changed comparison.

## Must Not

- Withhold the repair card because some truthiness assertion exists.
- Credit `assert not` on a non-bool owner as an exact pin (#13620 stays).
