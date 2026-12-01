# Golden Output Changes

## Pending — python_boundary_unbound_argument (1)

Reason:
RIPR-SPEC-0028: an undefined sibling argument prevents the owner call on both Python versions

Command:
`cargo xtask goldens bless python_boundary_unbound_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_boundary_unbound_argument (2)

Reason:
RIPR-SPEC-0028: pin the missing argument verdict in full human output

Command:
`cargo xtask goldens bless python_boundary_unbound_argument --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_boundary_unbound_argument (3)

Reason:
RIPR-SPEC-0028: show the unresolved argument before owner entry and advise binding it

Command:
`cargo xtask goldens bless python_boundary_unbound_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
