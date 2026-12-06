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
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless python_module_container_record_unread_no_exposed_credit --reason "..."`

Updated:
- `expected/human.txt`
