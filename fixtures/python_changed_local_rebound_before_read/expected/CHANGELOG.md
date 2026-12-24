# Golden Output Changes

## Pending — python_changed_local_rebound_before_read (3)

Reason:
RIPR-SPEC-0311: the generic no-repair-card reason no longer denies a Missing check the finding prints (#19532)

Command:
`cargo xtask goldens bless python_changed_local_rebound_before_read --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_changed_local_rebound_before_read (1)

Reason:
RIPR-SPEC-0238: a changed local rebound before any read is not observed by the result (#18742)

Command:
`cargo xtask goldens bless python_changed_local_rebound_before_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_changed_local_rebound_before_read (2)

Reason:
RIPR-SPEC-0238: an overwritten changed value is named instead of asking for another output assertion (#19856 review)

Command:
`cargo xtask goldens bless python_changed_local_rebound_before_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_changed_local_rebound_before_read (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
