# Golden Output Changes

## Pending — predicate_oracle_gated_mod_admitted (1)

Reason:
RIPR-SPEC-0197: unknown-availability gated module admits a predicate equality; the exact-value far oracle is retained as weak evidence (#14537)

Command:
`cargo xtask goldens bless predicate_oracle_gated_mod_admitted --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — predicate_oracle_gated_mod_admitted (2)

Reason:
RIPR-SPEC-0197: the gated mod admits a predicate equality only under the #14463 shared-gate rule, so the owner now lives inside the gated module (#14537, #14599)

Command:
`cargo xtask goldens bless predicate_oracle_gated_mod_admitted --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — predicate_oracle_gated_mod_admitted (3)

Reason:
RIPR-SPEC-0197: re-bless the gated-mod admitted fixture onto the shortened unknown-class next-step hedge from #14780

Command:
`cargo xtask goldens bless predicate_oracle_gated_mod_admitted --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — predicate_oracle_gated_mod_admitted (4)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless predicate_oracle_gated_mod_admitted --reason "..."`

Updated:
- `expected/human.txt`

## Pending — predicate_oracle_gated_mod_admitted (5)

Reason:
RIPR-SPEC-0197: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless predicate_oracle_gated_mod_admitted --reason "..."`

Updated:
- `expected/human.txt`

## Pending — predicate_oracle_gated_mod_admitted (6)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless predicate_oracle_gated_mod_admitted --reason "..."`

Updated:
- `expected/human.txt`
