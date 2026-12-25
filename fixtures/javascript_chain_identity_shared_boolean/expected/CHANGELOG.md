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
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 775a7772cd68208d06e36ba827c2d16b89e3dcd1; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47878954238); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge 775a7772

Command:
`cargo xtask goldens bless javascript_chain_identity_shared_boolean --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_chain_identity_shared_boolean (4)

Reason:
RIPR-SPEC-0088: JavaScript preview check JSON states the same top-level canonical_gap_id its repair route uses, so continue can match the gap (#17343)

Command:
`cargo xtask goldens bless javascript_chain_identity_shared_boolean --reason "..."`

Updated:
- `expected/check.json`

## Pending — javascript_chain_identity_shared_boolean (5)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless javascript_chain_identity_shared_boolean --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
