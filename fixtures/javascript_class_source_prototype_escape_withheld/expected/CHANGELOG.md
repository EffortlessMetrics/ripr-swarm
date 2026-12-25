# Golden Output Changes

## Pending — javascript_class_source_prototype_escape_withheld (1)

Reason:
RIPR-SPEC-0243: #19486 a class method replaced through a prototype handed to a helper in its own source stays no_static_path

Command:
`cargo xtask goldens bless javascript_class_source_prototype_escape_withheld --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_class_source_prototype_escape_withheld (2)

Reason:
RIPR-SPEC-0243: #19486 re-bless on main's repair-packet wording after the main merge

Command:
`cargo xtask goldens bless javascript_class_source_prototype_escape_withheld --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_class_source_prototype_escape_withheld (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless javascript_class_source_prototype_escape_withheld --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
