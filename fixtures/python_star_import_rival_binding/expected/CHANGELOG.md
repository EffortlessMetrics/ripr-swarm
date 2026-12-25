# Golden Output Changes

## Pending — python_star_import_rival_binding (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0108 (#13737, #14035): capture the rival star-source binding case

Command:
`cargo xtask goldens bless python_star_import_rival_binding --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_star_import_rival_binding (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
