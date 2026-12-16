# Golden Output Changes

## Pending — owner_pin_collapsing_step_masks_change_control (1)

Reason:
RIPR-SPEC-0197: a value-collapsing step around the changed part of a tail refuses the exact pin (#17872)

Command:
`cargo xtask goldens bless owner_pin_collapsing_step_masks_change_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
