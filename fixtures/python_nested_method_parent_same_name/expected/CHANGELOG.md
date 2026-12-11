# Golden Output Changes

## Pending — python_nested_method_parent_same_name (1)

Reason:
RIPR-SPEC-0238: a nested def is reached only through its qualified enclosing function (#19074)

Command:
`cargo xtask goldens bless python_nested_method_parent_same_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
