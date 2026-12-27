# Golden Output Changes

## Pending — python_class_attr_foreign_reader_no_credit (1)

Reason:
RIPR-SPEC-0238: a class-attribute reader counts only on an owner instance (#18854)

Command:
`cargo xtask goldens bless python_class_attr_foreign_reader_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_class_attr_foreign_reader_no_credit (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
