# Golden Output Changes

## Pending — javascript_tap_registration (1)

Reason:
RIPR-SPEC-0085 and RIPR-SPEC-0108: #9187 named registration, native runner controls and independent oracle pins

Command:
`cargo xtask goldens bless javascript_tap_registration --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_tap_computed_string_names (2)

Reason:
RIPR-SPEC-0085: regenerate expected output after merging main (evidence_stages and preview note format)

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_tap_computed_string_names (3)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_tap_computed_string_names (4)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — javascript_tap_computed_string_names (5)

Reason:
#15325: JavaScript findings added on main name JavaScript in human output

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_tap_computed_string_names (6)

Reason:
RIPR-SPEC-0085: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless javascript_tap_computed_string_names --reason "..."`

Updated:
- `expected/human.txt`
