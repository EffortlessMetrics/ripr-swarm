# Golden Output Changes

## Pending — python_deleted_guarded_assignment_outside (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0156: verify guarded deleted assignment reach in the Python evidence-promotion corpus (#12228)

Command:
`cargo xtask goldens bless python_deleted_guarded_assignment_outside --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_deleted_guarded_assignment_outside (2)

Reason:
RIPR-SPEC-0152: #17794 check JSON severity is the effective finding severity (unconfirmed reach or base-side warning reads note)

Command:
`cargo xtask goldens bless python_deleted_guarded_assignment_outside --reason "..."`

Updated:
- `expected/check.json`
