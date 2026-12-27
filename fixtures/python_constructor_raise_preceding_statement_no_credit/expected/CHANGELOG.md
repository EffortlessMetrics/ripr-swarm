# Golden Output Changes

## Pending — python_constructor_raise_preceding_statement_no_credit (1)

Reason:
RIPR-SPEC-0028: a statement beside the class build in a raises body earns no constructor raise credit (#19746)

Command:
`cargo xtask goldens bless python_constructor_raise_preceding_statement_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_constructor_raise_preceding_statement_no_credit (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
