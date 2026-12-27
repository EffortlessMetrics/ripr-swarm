# Golden Output Changes

## Pending — python_class_export_constant_boundary (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108 (#14035): capture the class-export package constant case

Command:
`cargo xtask goldens bless python_class_export_constant_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_class_export_constant_boundary (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
