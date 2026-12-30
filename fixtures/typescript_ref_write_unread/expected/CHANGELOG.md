# Golden Output Changes

## Pending — typescript_ref_write_unread (1)

Reason:
RIPR-SPEC-0246: rule 13b, a ref write is credited only by a later read (#21299)

Command:
`cargo xtask goldens bless typescript_ref_write_unread --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
