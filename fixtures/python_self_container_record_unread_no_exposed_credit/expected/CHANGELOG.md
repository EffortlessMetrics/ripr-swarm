# Golden Output Changes

## Pending — python_self_container_record_unread_no_exposed_credit (1)

Reason:
RIPR-SPEC-0238: #16010 pins a recorded value no test reads back as weakly exposed

Command:
`cargo xtask goldens bless python_self_container_record_unread_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_self_container_record_unread_no_exposed_credit (2)

Reason:
RIPR-SPEC-0238: recorded-container advice asks for the recorded values

Command:
`cargo xtask goldens bless python_self_container_record_unread_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_self_container_record_unread_no_exposed_credit (3)

Reason:
RIPR-SPEC-0238: re-render after merging main's human-output format changes

Command:
`cargo xtask goldens bless python_self_container_record_unread_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_self_container_record_unread_no_exposed_credit (4)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_self_container_record_unread_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
