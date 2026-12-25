# Golden Output Changes

## Pending — python_dropped_next_default (1)

Reason:
RIPR-SPEC-0238: #18201 new fixture, guard-body loop input and dropped next default

Command:
`cargo xtask goldens bless python_dropped_next_default --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_dropped_next_default (2)

Reason:
RIPR-SPEC-0238: #18201 next-default discriminator wording

Command:
`cargo xtask goldens bless python_dropped_next_default --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_dropped_next_default (3)

Reason:
RIPR-SPEC-0238: #18201 add human-full golden

Command:
`cargo xtask goldens bless python_dropped_next_default --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_dropped_next_default (4)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
