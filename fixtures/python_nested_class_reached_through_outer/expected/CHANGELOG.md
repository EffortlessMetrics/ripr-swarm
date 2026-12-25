# Golden Output Changes

## Pending — python_nested_class_reached_through_outer (1)

Reason:
RIPR-SPEC-0028: a nested class's method is reached through the outer class (#20581)

Command:
`cargo xtask goldens bless python_nested_class_reached_through_outer --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
