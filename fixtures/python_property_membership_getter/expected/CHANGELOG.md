# Golden Output Changes

## Pending — python_property_membership_getter (1)

Reason:
RIPR-SPEC-0238: independent no-promotion control for a member added to a self-attribute membership in a plain property getter (#15490)

Command:
`cargo xtask goldens bless python_property_membership_getter --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_property_membership_getter (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
