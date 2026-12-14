# Golden Output Changes

## Pending — typescript_object_spread_before_sibling_read (1)

Reason:
RIPR-SPEC-0243: rule 24 key-level edits; an untouched-field read does not witness the edit (#18007)

Command:
`cargo xtask goldens bless typescript_object_spread_before_sibling_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_object_spread_before_sibling_read (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_object_spread_before_sibling_read --reason "..."`

Updated:
- `expected/human.txt`
