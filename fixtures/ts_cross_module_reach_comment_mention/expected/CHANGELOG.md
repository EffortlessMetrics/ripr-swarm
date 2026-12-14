# Golden Output Changes

## Pending — ts_cross_module_reach_comment_mention (1)

Reason:
RIPR-SPEC-0243: #18983 comment mention keeps the cross-module caller edge

Command:
`cargo xtask goldens bless ts_cross_module_reach_comment_mention --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — ts_cross_module_reach_comment_mention (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless ts_cross_module_reach_comment_mention --reason "..."`

Updated:
- `expected/human.txt`
