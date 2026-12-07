# Golden Output Changes

## Pending — clone_field_pin_self_comparison_keeps_credit (1)

Reason:
RIPR-SPEC-0094: a related assertion comparing a value with a copy of itself is capped at weak unless the #6692 clone-field pin admits it (#13037)

Command:
`cargo xtask goldens bless clone_field_pin_self_comparison_keeps_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — clone_field_pin_self_comparison_keeps_credit (2)

Reason:
RIPR-SPEC-0122: merge of main, adopt main's Summary candidate-line and Terms gloss wording (#15313, #15336) in this PR's new fixtures; no class, strength or row change

Command:
`cargo xtask goldens bless clone_field_pin_self_comparison_keeps_credit --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
