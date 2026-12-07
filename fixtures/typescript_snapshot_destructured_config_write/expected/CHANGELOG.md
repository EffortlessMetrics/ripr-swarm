# Golden Output Changes

## Pending — typescript_snapshot_destructured_config_write (1)

Reason:
RIPR-SPEC-0258: destructured config writes withhold strong committed-snapshot credit; independent honesty case pins medium

Command:
`cargo xtask goldens bless typescript_snapshot_destructured_config_write --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_snapshot_destructured_config_write (2)

Reason:
RIPR-SPEC-0258: include the full generated human projection required by the independent honesty assertions

Command:
`cargo xtask goldens bless typescript_snapshot_destructured_config_write --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_snapshot_destructured_config_write (3)

Reason:
RIPR-SPEC-0258: align the new regression fixture with the integrated evidence_stages output contract while retaining medium snapshot credit

Command:
`cargo xtask goldens bless typescript_snapshot_destructured_config_write --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_snapshot_destructured_config_write (4)

Reason:
RIPR-SPEC-0258: refresh the human reach glossaries and their wrapping (#16429, #16460), and use one blank line before the preview note (#14957, #15147). The fixture still reports one weakly_exposed finding with a medium snapshot oracle.

Command:
`cargo xtask goldens bless typescript_snapshot_destructured_config_write --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_snapshot_destructured_config_write (5)

Reason:
RIPR-SPEC-0258: adopt main's #17010 repair-start wording

Command:
`cargo xtask goldens bless typescript_snapshot_destructured_config_write --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_snapshot_destructured_config_write (6)

Reason:
RIPR-SPEC-0258: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless typescript_snapshot_destructured_config_write --reason "..."`

Updated:
- `expected/human.txt`
