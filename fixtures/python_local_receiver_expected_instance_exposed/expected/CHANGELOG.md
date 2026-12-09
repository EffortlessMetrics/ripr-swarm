# Golden Output Changes

## Pending — python_local_receiver_expected_instance_exposed (1)

Reason:
RIPR-SPEC-0238: a local bound once to the owner class stays a receiver when the class is constructed again (#17495)

Command:
`cargo xtask goldens bless python_local_receiver_expected_instance_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_local_receiver_expected_instance_exposed (2)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #18418 merge 634b9c34baee15240a139d092bfe5d2d0cb2cc12; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/48418678811); note: RIPR-SPEC-0122: print the selected preview verdict on the first State line

Command:
`cargo xtask goldens bless python_local_receiver_expected_instance_exposed --reason "..."`

Updated:
- `expected/human.txt`
