# Golden Output Changes

## Pending — python_exit_above_guard_weakly_exposed (3)

Reason:
RIPR-SPEC-0260: the reason no longer says no input satisfies the guard, which the observed input 95 does (#17848)

Command:
`cargo xtask goldens bless python_exit_above_guard_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_exit_above_guard_weakly_exposed (1)

Reason:
RIPR-SPEC-0260: #17965 over-credit fixtures

Command:
`cargo xtask goldens bless python_exit_above_guard_weakly_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_exit_above_guard_weakly_exposed (2)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
