# Golden Output Changes

## Pending — python_constructor_base_class_off_boundary_no_credit (2)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_constructor_base_class_off_boundary_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_constructor_base_class_off_boundary_no_credit (1)

Reason:
RIPR-SPEC-0028: #19864 abstaining constructor rows fail closed

Command:
`cargo xtask goldens bless python_constructor_base_class_off_boundary_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_constructor_base_class_off_boundary_no_credit (2)

Reason:
RIPR-SPEC-0028: #19864 a dunder base method keeps the constructor rows abstaining

Command:
`cargo xtask goldens bless python_constructor_base_class_off_boundary_no_credit --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_constructor_base_class_off_boundary_no_credit (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
