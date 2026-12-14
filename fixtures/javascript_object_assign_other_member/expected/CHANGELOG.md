# Golden Output Changes

## Pending — javascript_object_assign_other_member

Reason:
RIPR-SPEC-0243 #17346. Describe observed `assert.*` checks without inferring a test runner.

Command:
`ripr check --root fixtures/javascript_object_assign_other_member/input --diff fixtures/javascript_object_assign_other_member/diff.patch --mode fast` with the affected output formats.

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — javascript_object_assign_other_member (1)

Reason:
RIPR-SPEC-0243: new fixture for #17990, Object.assign over the owner export and the other-member control

Command:
`cargo xtask goldens bless javascript_object_assign_other_member --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
