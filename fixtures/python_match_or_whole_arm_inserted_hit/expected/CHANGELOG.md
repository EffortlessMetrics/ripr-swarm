# Golden Output Changes

## Pending — python_match_or_whole_arm_inserted_hit (1)

Reason:
RIPR-SPEC-0108: an inserted literal match arm changes the observed return (#16300)

Command:
`cargo xtask goldens bless python_match_or_whole_arm_inserted_hit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_match_or_whole_arm_inserted_hit (2)

Reason:
RIPR-SPEC-0260: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_match_or_whole_arm_inserted_hit --reason "..."`

Updated:
- `expected/human.txt`
