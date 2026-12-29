# Golden Output Changes

## Pending — python_guard_body_loop_input (1)

Reason:
RIPR-SPEC-0238: #18201 new fixture, guard-body loop input and dropped next default

Command:
`cargo xtask goldens bless python_guard_body_loop_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_guard_body_loop_input (2)

Reason:
RIPR-SPEC-0238: #18201 add human-full golden

Command:
`cargo xtask goldens bless python_guard_body_loop_input --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_guard_body_loop_input (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
