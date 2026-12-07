# Golden Output Changes

## Pending — javascript_chain_identity_shared_boolean (1)

Reason:
RIPR-SPEC-0243: new fixture pinning #17137 (a shared value keyword is not a changed-sink flow)

Command:
`cargo xtask goldens bless javascript_chain_identity_shared_boolean --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_chain_identity_shared_boolean (2)

Reason:
RIPR-SPEC-0243: refresh #17137 fixture after main's repair-field inventory change

Command:
`cargo xtask goldens bless javascript_chain_identity_shared_boolean --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — javascript_chain_identity_shared_boolean (3)

Reason:
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless javascript_chain_identity_shared_boolean --reason "..."`

Updated:
- `expected/human.txt`
