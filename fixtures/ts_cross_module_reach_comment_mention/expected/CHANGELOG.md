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
RIPR-SPEC-0122 #19440: the finding reads static_unknown and its Next step asks for a hand check, so the no-repair-start line ends with that hand check instead of asking for a stronger test; check.json unchanged

Command:
`cargo xtask goldens bless ts_cross_module_reach_comment_mention --reason "..."`

Updated:
- `expected/human.txt`

## Pending — ts_cross_module_reach_comment_mention (3)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless ts_cross_module_reach_comment_mention --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
