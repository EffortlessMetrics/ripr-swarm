# Golden Output Changes

## Pending — python_local_receiver_field_literal_exposed (1)

Reason:
RIPR-SPEC-0108: real-repo honesty pair from #17495 (python_local_receiver_field_literal_exposed), #17412

Command:
`cargo xtask goldens bless python_local_receiver_field_literal_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_local_receiver_field_literal_exposed (2)

Reason:
RIPR-SPEC-0108: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_local_receiver_field_literal_exposed --reason "..."`

Updated:
- `expected/human.txt`
