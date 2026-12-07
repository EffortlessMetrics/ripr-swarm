# Golden Output Changes

## Pending — rust_multi_site_helper_reach (1)

Reason:
RIPR-SPEC-0159/#14918: a helper the reached entry calls at several sites carries reach through a reach-only hop

Command:
`cargo xtask goldens bless rust_multi_site_helper_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_multi_site_helper_reach (2)

Reason:
RIPR-SPEC-0122: #15336 unconfirmed-reach note severity, possible-gap State line, legend and Terms glosses

Command:
`cargo xtask goldens bless rust_multi_site_helper_reach --reason "..."`

Updated:
- `expected/human.txt`

## Pending — rust_multi_site_helper_reach (3)

Reason:
RIPR-SPEC-0159/#14874: identify the starts_with conjunct on the changed length comparison while keeping infection unknown.

Command:
`cargo xtask goldens bless rust_multi_site_helper_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_multi_site_helper_reach (4)

Reason:
RIPR-SPEC-0159: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless rust_multi_site_helper_reach --reason "..."`

Updated:
- `expected/human.txt`
