# Golden Output Changes

## Pending — python_owner_name_in_string_key (1)

Reason:
RIPR-SPEC-0238: owner name in a string key is not a reference (#19178)

Command:
`cargo xtask goldens bless python_owner_name_in_string_key --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_owner_name_in_string_key (2)

Reason:
RIPR-SPEC-0238: human-full surface for the honesty case (#19178)

Command:
`cargo xtask goldens bless python_owner_name_in_string_key --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_owner_name_in_string_key (3)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_owner_name_in_string_key --reason "..."`

Updated:
- `expected/human.txt`
