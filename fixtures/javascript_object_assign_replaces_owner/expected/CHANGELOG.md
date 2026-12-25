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
RIPR-SPEC-0122: the Summary's unconfirmed-link qualifier says no test is known to notice or reach the change (#18346)

Command:
`cargo xtask goldens bless javascript_object_assign_replaces_owner --reason "..."`

Updated:
- `expected/human.txt`

## Pending — javascript_object_assign_replaces_owner (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless javascript_object_assign_replaces_owner --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
