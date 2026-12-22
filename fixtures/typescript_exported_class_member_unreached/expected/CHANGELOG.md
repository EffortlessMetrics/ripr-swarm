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
RIPR-SPEC-0088: runner-neutral preview card limits line (#19729)

Command:
`cargo xtask goldens bless typescript_exported_class_member_unreached --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
