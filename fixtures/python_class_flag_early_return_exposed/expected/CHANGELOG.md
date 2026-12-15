# Golden Output Changes

## Pending — python_class_flag_early_return_exposed (1)

Reason:
RIPR-SPEC-0238: an assertion after an early return the test always takes is not read (#18853)

Command:
`cargo xtask goldens bless python_class_flag_early_return_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_class_flag_early_return_exposed (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_class_flag_early_return_exposed --reason "..."`

Updated:
- `expected/human.txt`
