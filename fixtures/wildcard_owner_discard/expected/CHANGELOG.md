# Golden Output Changes

## Pending — wildcard_owner_discard (1)

Reason:
RIPR-SPEC-0094: real wildcard discard retains one weak finding and its unrelated assertion; independent RIPR-SPEC-0108 pins reject false promotion.

Command:
`cargo xtask goldens bless wildcard_owner_discard --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — wildcard_owner_discard (2)

Reason:
RIPR-SPEC-0108: include the complete human projection required by independent class and oracle invariants; classifications unchanged.

Command:
`cargo xtask goldens bless wildcard_owner_discard --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_owner_discard (3)

Reason:
RIPR-SPEC-0094: human.txt regenerated after merging main (check-screen wording)

Command:
`cargo xtask goldens bless wildcard_owner_discard --reason "..."`

Updated:
- `expected/human.txt`

## Pending — wildcard_owner_discard (4)

Reason:
RIPR-SPEC-0231: assert_eq!(matches!(Some(100), Some(_)), true) is a side-only pattern, so the related-test oracle reads smoke_only instead of exact_value; the finding stays weakly_exposed (#16290)

Command:
`cargo xtask goldens bless wildcard_owner_discard --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — wildcard_owner_discard (5)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless wildcard_owner_discard --reason "..."`

Updated:
- `expected/human.txt`

## Pending — wildcard_owner_discard (6)

Reason:
RIPR-SPEC-0122: #15336 human-full Terms line stops claiming test reach for weakly_exposed and reachable_unrevealed

Command:
`cargo xtask goldens bless wildcard_owner_discard --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — wildcard_owner_discard (7)

Reason:
RIPR-SPEC-0094: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless wildcard_owner_discard --reason "..."`

Updated:
- `expected/human.txt`

## Pending — wildcard_owner_discard (8)

Reason:
RIPR-SPEC-0094: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless wildcard_owner_discard --reason "..."`

Updated:
- `expected/human.txt`
