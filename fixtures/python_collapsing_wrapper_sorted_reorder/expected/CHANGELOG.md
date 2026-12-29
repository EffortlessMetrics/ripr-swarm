# Golden Output Changes

## Pending — python_collapsing_wrapper_sorted_reorder (1)

Reason:
RIPR-SPEC-0238: #17968 collapsing wrapper reorder

Command:
`cargo xtask goldens bless python_collapsing_wrapper_sorted_reorder --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_collapsing_wrapper_sorted_reorder (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
