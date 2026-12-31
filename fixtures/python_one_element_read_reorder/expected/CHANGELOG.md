# Golden Output Changes

## Pending — python_one_element_read_reorder (1)

Reason:
RIPR-SPEC-0238: One `exposed` finding: a strong assertion reads the order inside the element.

Command:
`cargo xtask goldens bless python_one_element_read_reorder --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
