# Golden Output Changes

## Pending — javascript_object_assign_replaces_owner (1)

Reason:
RIPR-SPEC-0243: new fixture for #17990, Object.assign over the owner export and the other-member control

Command:
`cargo xtask goldens bless javascript_object_assign_replaces_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_object_assign_replaces_owner (2)

Reason:
RIPR-SPEC-0088: #17796 a TypeScript preview gap id is named on human, GitHub and SARIF as in check JSON

Command:
`cargo xtask goldens bless javascript_object_assign_replaces_owner --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
