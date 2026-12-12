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
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_local_receiver_expected_instance_exposed --reason "..."`

Updated:
- `expected/human.txt`
