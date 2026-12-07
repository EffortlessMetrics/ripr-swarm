# Golden Output Changes

## Pending — rust_dyn_box_bare_object_other_file (1)

Reason:
RIPR-SPEC-0001: a Box<dyn Trait> binding dispatches the trait's methods to the boxed value's impl (#15277)

Command:
`cargo xtask goldens bless rust_dyn_box_bare_object_other_file --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_dyn_box_bare_object_other_file (2)

Reason:
RIPR-SPEC-0001: the fixture patch drops its trailing blank context line, which changes the recorded diff identity (#15277)

Command:
`cargo xtask goldens bless rust_dyn_box_bare_object_other_file --reason "..."`

Updated:
- `expected/check.json`

## Pending — rust_dyn_box_bare_object_other_file (3)

Reason:
RIPR-SPEC-0001: rebless the dyn-box fixtures for main's reached-but-not-noticed summary wording (#15277)

Command:
`cargo xtask goldens bless rust_dyn_box_bare_object_other_file --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_dyn_box_bare_object_other_file (4)

Reason:
RIPR-SPEC-0001: rebless the dyn-box fixtures for main's why-unrevealed wording (#15277)

Command:
`cargo xtask goldens bless rust_dyn_box_bare_object_other_file --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_dyn_box_bare_object_other_file (5)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_dyn_box_bare_object_other_file --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_dyn_box_bare_object_other_file (6)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_dyn_box_bare_object_other_file --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_dyn_box_bare_object_other_file (7)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_dyn_box_bare_object_other_file --reason "..."`

Updated:
- `expected/human.txt`
