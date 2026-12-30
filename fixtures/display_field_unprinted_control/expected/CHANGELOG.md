# Golden Output Changes

## Pending — display_field_unprinted_control (1)

Reason:
RIPR-SPEC-0225: #18826 control - the Display impl does not print the changed field, so an exact rendering cannot pin it and the finding stays weakly_exposed

Command:
`cargo xtask goldens bless display_field_unprinted_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — display_field_unprinted_control (2)

Reason:
RIPR-SPEC-0225: #18826 control - add the human-full golden the corpus expected_class assertion reads; the Display impl does not print the changed field so the finding stays weakly_exposed

Command:
`cargo xtask goldens bless display_field_unprinted_control --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — display_field_unprinted_control (3)

Reason:
RIPR-SPEC-0225: control fixture uses the format spelling, the only one decision 13 credits (#18826)

Command:
`cargo xtask goldens bless display_field_unprinted_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
