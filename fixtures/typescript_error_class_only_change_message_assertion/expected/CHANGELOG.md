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
RIPR-SPEC-0088: #17796 a TypeScript preview gap id is named on human, GitHub and SARIF as in check JSON

Command:
`cargo xtask goldens bless typescript_error_class_only_change_message_assertion --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
