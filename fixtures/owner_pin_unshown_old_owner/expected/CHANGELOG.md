# Golden Output Changes

## Pending — owner_pin_unshown_old_owner (1)

Reason:
RIPR-SPEC-0197: a bare-call pin reads the old owner, not the old line over the new owner

Command:
`cargo xtask goldens bless owner_pin_unshown_old_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
