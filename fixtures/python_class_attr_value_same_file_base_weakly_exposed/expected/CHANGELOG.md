# Golden Output Changes

## Pending — python_class_attr_value_same_file_base_weakly_exposed (1)

Reason:
RIPR-SPEC-0238: #17970 class attribute under a same-file base

Command:
`cargo xtask goldens bless python_class_attr_value_same_file_base_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_class_attr_value_same_file_base_weakly_exposed (2)

Reason:
RIPR-SPEC-0122: patch-only --diff check names the missing base for a gap-bound start (#17584 after fixture landed)

Command:
`cargo xtask goldens bless python_class_attr_value_same_file_base_weakly_exposed --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_class_attr_value_same_file_base_weakly_exposed (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
