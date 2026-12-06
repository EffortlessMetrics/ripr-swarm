# Golden Output Changes

## Pending — typescript_vitest_ternary_boundary_whole_call (1)

Reason:
RIPR-SPEC-0243: an exact assertion on an input the changed return evaluates differently witnesses a conditional that gains a comparison; an input both versions agree on does not (#16325)

Command:
`cargo xtask goldens bless typescript_vitest_ternary_boundary_whole_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_vitest_ternary_boundary_whole_call (2)

Reason:
RIPR-SPEC-0243: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge 4eb64309561a980b9bb7204482f30b32552b1d0c; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47607298989); note: Evidence legend prints once after the top finding (DX default-output layout); re-dispatch on merged-main head

Command:
`cargo xtask goldens bless typescript_vitest_ternary_boundary_whole_call --reason "..."`

Updated:
- `expected/human.txt`
