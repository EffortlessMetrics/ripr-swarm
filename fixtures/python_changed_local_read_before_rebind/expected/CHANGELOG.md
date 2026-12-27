# Golden Output Changes

## Pending — python_changed_local_read_before_rebind (1)

Reason:
RIPR-SPEC-0238: a changed local rebound before any read is not observed by the result (#18742)

Command:
`cargo xtask goldens bless python_changed_local_read_before_rebind --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
