# Golden Output Changes

## Pending — python_built_object_member_reads_argument (1)

Reason:
RIPR-SPEC-0238: One `exposed` finding: a strong assertion reads the attribute that holds the changed argument.

Command:
`cargo xtask goldens bless python_built_object_member_reads_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
