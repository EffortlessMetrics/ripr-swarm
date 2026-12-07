# Golden Output Changes

## Pending — python_recorded_container_assert_message (1)

Reason:
RIPR-SPEC-0238: a private recorded-value reader in an assert failure message observes neither passing version (#16569)

Command:
`cargo xtask goldens bless python_recorded_container_assert_message --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_recorded_container_assert_message (2)

Reason:
RIPR-SPEC-0108: retain the full human projection for the expected weakly_exposed recorded-container finding (#16569)

Command:
`cargo xtask goldens bless python_recorded_container_assert_message --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_recorded_container_assert_message (3)

Reason:
RIPR-SPEC-0238: the passing assertion and discarded reader-name string do not observe the changed recorded value (#16569)

Command:
`cargo xtask goldens bless python_recorded_container_assert_message --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_recorded_container_assert_message (4)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_recorded_container_assert_message --reason "..."`

Updated:
- `expected/human.txt`
