# Golden Output Changes

## Pending — rust_dyn_box_default_not_overridden_box (1)

Reason:
RIPR-SPEC-0001: a Box<dyn Trait> call on a type that keeps the changed default reaches it beside an override (#15752)

Command:
`cargo xtask goldens bless rust_dyn_box_default_not_overridden_box --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — rust_dyn_box_default_not_overridden_box (2)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_dyn_box_default_not_overridden_box --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_dyn_box_default_not_overridden_box (3)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless rust_dyn_box_default_not_overridden_box --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — rust_dyn_box_default_not_overridden_box (4)

Reason:
RIPR-SPEC-0001: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless rust_dyn_box_default_not_overridden_box --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_dyn_box_default_not_overridden_box (5)

Reason:
RIPR-SPEC-0001: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless rust_dyn_box_default_not_overridden_box --reason "..."`

Updated:
- `expected/human.txt`
