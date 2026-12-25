# Golden Output Changes

## Pending — python_deleted_guarded_assignment_entered (1)

Reason:
RIPR-SPEC-0028 and RIPR-SPEC-0156: verify guarded deleted assignment reach in the Python evidence-promotion corpus (#12228)

Command:
`cargo xtask goldens bless python_deleted_guarded_assignment_entered --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_deleted_guarded_assignment_entered (2)

Reason:
RIPR-SPEC-0028: removal-only state names what to check, not edit-target wording (#17401)

Command:
`cargo xtask goldens bless python_deleted_guarded_assignment_entered --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_deleted_guarded_assignment_entered (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless python_deleted_guarded_assignment_entered --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
