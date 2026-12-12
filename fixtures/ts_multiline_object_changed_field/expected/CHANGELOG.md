# Golden Output Changes

## Pending — ts_multiline_object_changed_field (1)

Reason:
RIPR-SPEC-0243: new fixture pinning the #17981 multi-line returned-literal sibling-field rule

Command:
`cargo xtask goldens bless ts_multiline_object_changed_field --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_multiline_object_changed_field (2)

Reason:
RIPR-SPEC-0088: #17796 a TypeScript preview gap id is named on human, GitHub and SARIF as in check JSON

Command:
`cargo xtask goldens bless ts_multiline_object_changed_field --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
