# Golden Output Changes

## Pending — python_changed_local_rebound_before_read (1)

Reason:
RIPR-SPEC-0238: a changed local rebound before any read is not observed by the result (#18742)

Command:
`cargo xtask goldens bless python_changed_local_rebound_before_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
