# Golden Output Changes

## Pending — python_nested_module_parent_control (1)

Reason:
RIPR-SPEC-0238: a nested def is reached only through its qualified enclosing function (#19074)

Command:
`cargo xtask goldens bless python_nested_module_parent_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
