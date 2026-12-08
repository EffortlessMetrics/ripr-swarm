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

## Pending — clone_field_pin_self_comparison_keeps_credit (3)

Reason:
RIPR-SPEC-0094: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless clone_field_pin_self_comparison_keeps_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — clone_field_pin_self_comparison_keeps_credit (4)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless clone_field_pin_self_comparison_keeps_credit --reason "..."`

Updated:
- `expected/human.txt`
