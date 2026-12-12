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
RIPR-SPEC-0152: #17794 check JSON severity is the effective finding severity (unconfirmed reach or base-side warning reads note)

Command:
`cargo xtask goldens bless javascript_object_assign_replaces_owner --reason "..."`

Updated:
- `expected/check.json`
