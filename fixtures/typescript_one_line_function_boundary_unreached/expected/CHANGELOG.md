# Golden Output Changes

## Pending — typescript_one_line_function_boundary_unreached (1)

Reason:
RIPR-SPEC-0027: #17361 one-line function returned comparison is a predicate probe

Command:
`cargo xtask goldens bless typescript_one_line_function_boundary_unreached --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_one_line_function_boundary_unreached (2)

Reason:
RIPR-SPEC-0027: hosted formatting-only re-bless (renderer prose drift; PR #18418 merge 634b9c34baee15240a139d092bfe5d2d0cb2cc12; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48418678811); note: RIPR-SPEC-0122: print the selected preview verdict on the first State line

Command:
`cargo xtask goldens bless typescript_one_line_function_boundary_unreached --reason "..."`

Updated:
- `expected/human.txt`
