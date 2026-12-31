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
RIPR-SPEC-0243: a prototype write in the owner's file reads static_unknown with its related test listed, not no_static_path (#20492)

Command:
`cargo xtask goldens bless javascript_class_source_prototype_escape_withheld --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
