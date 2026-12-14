# Golden Output Changes

## Pending — python_owner_name_foreign_attribute (1)

Reason:
RIPR-SPEC-0238: a same-named attribute of another object is not the owner method (#19180)

Command:
`cargo xtask goldens bless python_owner_name_foreign_attribute --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_owner_name_foreign_attribute (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_owner_name_foreign_attribute --reason "..."`

Updated:
- `expected/human.txt`
