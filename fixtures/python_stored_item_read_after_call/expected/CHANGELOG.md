# Golden Output Changes

## Pending — python_stored_item_read_after_call (1)

Reason:
RIPR-SPEC-0238: a changed store the owner result does not carry is credited only when a test reads the slot (#17962)

Command:
`cargo xtask goldens bless python_stored_item_read_after_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
