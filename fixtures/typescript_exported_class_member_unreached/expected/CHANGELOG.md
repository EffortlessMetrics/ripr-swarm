# Golden Output Changes

## Pending — typescript_exported_class_member_unreached (1)

Reason:
RIPR-SPEC-0243: #17560 a helper behind an uncalled method, a static method or a setter of an exported class stays no_static_path

Command:
`cargo xtask goldens bless typescript_exported_class_member_unreached --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_exported_class_member_unreached (2)

Reason:
RIPR-SPEC-0243: main's no-linked-test advice now names the exported member that reaches the helper (drain) (#17560)

Command:
`cargo xtask goldens bless typescript_exported_class_member_unreached --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_exported_class_member_unreached (3)

Reason:
RIPR-SPEC-0250: adopt #18403's related-test wording after the main merge (#17560)

Command:
`cargo xtask goldens bless typescript_exported_class_member_unreached --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_exported_class_member_unreached (4)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_exported_class_member_unreached --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
