# Golden Output Changes

## Pending — python_one_element_collapse_reorder (1)

Reason:
RIPR-SPEC-0238: One `weakly_exposed` finding: rule 30 reads a builtin over the changed element as a coarse projection of that edit.

Command:
`cargo xtask goldens bless python_one_element_collapse_reorder --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
