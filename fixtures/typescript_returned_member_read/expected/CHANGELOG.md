# Golden Output Changes

## Pending — typescript_returned_member_read (1)

Reason:
RIPR-SPEC-0246: an edit to one member of an owner result is credited only by a test that reads it (#20694)

Command:
`cargo xtask goldens bless typescript_returned_member_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
