# Golden Output Changes

## Pending — invisible_change_owner_named_in_prose_control (1)

Reason:
RIPR-SPEC-0197: #17956 the owner's name in a test comment or message is not a call

Command:
`cargo xtask goldens bless invisible_change_owner_named_in_prose_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — invisible_change_owner_named_in_prose_control (2)

Reason:
RIPR-SPEC-0197: #17956 add the full human output the honesty corpus reads

Command:
`cargo xtask goldens bless invisible_change_owner_named_in_prose_control --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — invisible_change_owner_named_in_prose_control (3)

Reason:
RIPR-SPEC-0197: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless invisible_change_owner_named_in_prose_control --reason "..."`

Updated:
- `expected/human.txt`
