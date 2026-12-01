# Golden Output Changes

## Pending — python_boundary_unresolved_case_id (1)

Reason:
RIPR-SPEC-0028: an unread case ID prevents pytest collection from being established

Command:
`cargo xtask goldens bless python_boundary_unresolved_case_id --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_boundary_unresolved_case_id (2)

Reason:
RIPR-SPEC-0028: pin the uncertain collection verdict in full human output

Command:
`cargo xtask goldens bless python_boundary_unresolved_case_id --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_boundary_unresolved_case_id (3)

Reason:
RIPR-SPEC-0028: withhold the undecorated sibling and explain how to establish pytest collection

Command:
`cargo xtask goldens bless python_boundary_unresolved_case_id --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
