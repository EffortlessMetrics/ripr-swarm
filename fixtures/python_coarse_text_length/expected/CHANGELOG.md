# Golden Output Changes

## Pending — python_coarse_text_length (1)

Reason:
RIPR-SPEC-0238: retain runtime-supported coarse projection non-promotion controls for #12126

Command:
`cargo xtask goldens bless python_coarse_text_length --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_coarse_text_length (2)

Reason:
RIPR-SPEC-0122: one blank line, not two, separates the More block from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_coarse_text_length --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_coarse_text_length (3)

Reason:
human-full: one blank line, not two, separates the last finding from a trailing Note (#14318)

Command:
`cargo xtask goldens bless python_coarse_text_length --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_coarse_text_length (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless python_coarse_text_length --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_coarse_text_length (5)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless python_coarse_text_length --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_coarse_text_length (6)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_coarse_text_length --reason "..."`

Updated:
- `expected/human.txt`
