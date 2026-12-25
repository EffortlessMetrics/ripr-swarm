# Golden Output Changes

## Pending

Reason:
RIPR-SPEC-0243 (#6594). The literal in `toThrow("negative value")` has high extraction confidence. It does not distinguish the two error classes, so this finding stays weakly exposed.

Command:
`ripr check --root fixtures/typescript_error_class_only_change_message_assertion/input --diff fixtures/typescript_error_class_only_change_message_assertion/diff.patch --mode fast --json`

Updated:
- `expected/check.json`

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
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_error_class_only_change_message_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
