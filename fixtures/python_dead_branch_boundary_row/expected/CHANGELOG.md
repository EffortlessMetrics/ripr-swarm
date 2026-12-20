# Golden Output Changes

## Pending — python_dead_branch_boundary_row (1)

Reason:
RIPR-SPEC-0238: a call in a branch that never runs is no boundary witness (#19737)

Command:
`cargo xtask goldens bless python_dead_branch_boundary_row --reason "..."`

Updated:
- `expected/human-full.txt`
