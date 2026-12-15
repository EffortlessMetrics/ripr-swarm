# Golden Output Changes

## Pending — python_bound_receiver_field_store_returned_control (1)

Reason:
RIPR-SPEC-0238: #19409 bound-receiver credit guards (python_bound_receiver_field_store_returned_control)

Command:
`cargo xtask goldens bless python_bound_receiver_field_store_returned_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_bound_receiver_field_store_returned_control (2)

Reason:
RIPR-SPEC-0238: diff.patch context now matches input; only input_identity changes (#19409)

Command:
`cargo xtask goldens bless python_bound_receiver_field_store_returned_control --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_bound_receiver_field_store_returned_control (3)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_bound_receiver_field_store_returned_control --reason "..."`

Updated:
- `expected/human.txt`
