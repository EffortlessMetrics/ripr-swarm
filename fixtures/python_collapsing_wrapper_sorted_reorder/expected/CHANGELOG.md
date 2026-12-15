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
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_collapsing_wrapper_sorted_reorder --reason "..."`

Updated:
- `expected/human.txt`
