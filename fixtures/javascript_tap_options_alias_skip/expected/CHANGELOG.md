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

## Pending — javascript_tap_options_alias_skip (2)

Reason:
RIPR-SPEC-0085: regenerate expected output after merging main (evidence_stages and preview note format)

Command:
`cargo xtask goldens bless javascript_tap_options_alias_skip --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_tap_options_alias_skip (3)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless javascript_tap_options_alias_skip --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_tap_options_alias_skip (4)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless javascript_tap_options_alias_skip --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — javascript_tap_options_alias_skip (5)

Reason:
#15325: JavaScript findings added on main name JavaScript in human output

Command:
`cargo xtask goldens bless javascript_tap_options_alias_skip --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_tap_options_alias_skip (6)

Reason:
RIPR-SPEC-0311: check names the preview packet state instead of claiming the finding has no gap ID (#16326)

Command:
`cargo xtask goldens bless javascript_tap_options_alias_skip --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_tap_options_alias_skip (7)

Reason:
RIPR-SPEC-0311: the not-ready repair refusal quotes the TypeScript packet reason in plain words (changed-behavior evidence, not probe evidence) (#16326)

Command:
`cargo xtask goldens bless javascript_tap_options_alias_skip --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_tap_options_alias_skip (8)

Reason:
RIPR-SPEC-0085: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless javascript_tap_options_alias_skip --reason "..."`

Updated:
- `expected/human.txt`
