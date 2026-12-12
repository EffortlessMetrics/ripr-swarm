# Golden Output Changes

## Pending — typescript_changed_field_in_object_line (1)

Reason:
RIPR-SPEC-0243: name the changed field of a one-line object (#17566)

Command:
`cargo xtask goldens bless typescript_changed_field_in_object_line --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_changed_field_in_object_line (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_changed_field_in_object_line --reason "..."`

Updated:
- `expected/human.txt`
