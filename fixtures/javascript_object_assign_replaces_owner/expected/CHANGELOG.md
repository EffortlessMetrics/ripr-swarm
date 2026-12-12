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
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless javascript_object_assign_replaces_owner --reason "..."`

Updated:
- `expected/human.txt`
