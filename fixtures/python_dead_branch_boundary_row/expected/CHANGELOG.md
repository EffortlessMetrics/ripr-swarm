# Golden Output Changes

## Pending — python_dead_branch_boundary_row (1)

Reason:
RIPR-SPEC-0238: a call in a branch that never runs is no boundary witness (#19737)

Command:
`cargo xtask goldens bless python_dead_branch_boundary_row --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_dead_branch_boundary_row (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
