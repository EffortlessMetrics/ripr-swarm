# Golden Output Changes

## Pending — python_attribute_unpack_keeps_helper_reach (1)

Reason:
RIPR-SPEC-0028: #17645 attribute unpacking is not a namespace write

Command:
`cargo xtask goldens bless python_attribute_unpack_keeps_helper_reach --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
