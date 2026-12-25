# Golden Output Changes

## Pending — python_dropped_next_default_tee_mismatch (1)

Reason:
RIPR-SPEC-0028: new #18201 control

Command:
`cargo xtask goldens bless python_dropped_next_default_tee_mismatch --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_dropped_next_default_tee_mismatch (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
