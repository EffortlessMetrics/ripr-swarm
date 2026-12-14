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

## Pending — owner_pin_collapsing_step_masks_change_control (2)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless owner_pin_collapsing_step_masks_change_control --reason "..."`

Updated:
- `expected/human.txt`
