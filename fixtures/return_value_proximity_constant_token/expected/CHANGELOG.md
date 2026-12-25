# Golden Output Changes

## Pending — return_value_proximity_constant_token (1)

Reason:
RIPR-SPEC-0094: #18943 a proximity-only test's shared constant does not confirm a return value

Command:
`cargo xtask goldens bless return_value_proximity_constant_token --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — return_value_proximity_constant_token (2)

Reason:
RIPR-SPEC-0094: #18943 a proximity-only test's shared constant does not confirm a return value

Command:
`cargo xtask goldens bless return_value_proximity_constant_token --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — return_value_proximity_constant_token (3)

Reason:
RIPR-SPEC-0094: a same-file test that calls only std names lends no oracle to an inherent owner (#17469 over #18943)

Command:
`cargo xtask goldens bless return_value_proximity_constant_token --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — return_value_proximity_constant_token (4)

Reason:
RIPR-SPEC-0094: after merging main the repair view no longer reads the surrounding code as exposed, so the repair note names the missing return-value assertion (#17469)

Command:
`cargo xtask goldens bless return_value_proximity_constant_token --reason "..."`

Updated:
- `expected/human.txt`

## Pending — return_value_proximity_constant_token (5)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless return_value_proximity_constant_token --reason "..."`

Updated:
- `expected/human.txt`
