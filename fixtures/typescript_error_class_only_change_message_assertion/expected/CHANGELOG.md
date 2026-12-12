# Golden Output Changes

## Pending — typescript_error_class_only_change_message_assertion (1)

Reason:
RIPR-SPEC-0243: new fixture for #17989, a class-only error change under a message or class assertion

Command:
`cargo xtask goldens bless typescript_error_class_only_change_message_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_error_class_only_change_message_assertion (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_error_class_only_change_message_assertion --reason "..."`

Updated:
- `expected/human.txt`
