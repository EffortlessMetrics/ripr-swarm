# Golden Output Changes

## Pending — python_module_container_record_unread_no_exposed_credit

Reason:
RIPR-SPEC-0238: #16010 module container record unread by any test reads weakly_exposed

Command:
`cargo xtask goldens bless python_module_container_record_unread_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_module_container_record_unread_no_exposed_credit (1)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_module_container_record_unread_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
