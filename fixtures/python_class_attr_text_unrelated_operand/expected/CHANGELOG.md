# Golden Output Changes

## Pending — python_class_attr_text_unrelated_operand (1)

Reason:
RIPR-SPEC-0238: new negative fixture; the old message compared on a literal local stays weakly_exposed (#15646)

Command:
`cargo xtask goldens bless python_class_attr_text_unrelated_operand --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_class_attr_text_unrelated_operand (2)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless python_class_attr_text_unrelated_operand --reason "..."`

Updated:
- `expected/human.txt`
