# Golden Output Changes

## Pending — invisible_change_other_exit_control (1)

Reason:
RIPR-SPEC-0197: #20528 a changed return beside another exit is read by its own value

Command:
`cargo xtask goldens bless invisible_change_other_exit_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
