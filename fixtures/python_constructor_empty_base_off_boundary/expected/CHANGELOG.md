# Golden Output Changes

## Pending — python_constructor_empty_base_off_boundary (1)

Reason:
RIPR-SPEC-0238: an empty base class keeps the constructor rows (#19864)

Command:
`cargo xtask goldens bless python_constructor_empty_base_off_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_constructor_empty_base_off_boundary (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
