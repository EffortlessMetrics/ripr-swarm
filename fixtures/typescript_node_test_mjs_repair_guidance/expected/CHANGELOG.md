# Golden Output Changes

## Pending — typescript_node_test_mjs_repair_guidance (1)

Reason:
RIPR-SPEC-0085: new fixture for #17346 (node:test verify command and assertion style)

Command:
`cargo xtask goldens bless typescript_node_test_mjs_repair_guidance --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — typescript_node_test_mjs_repair_guidance (2)

Reason:
RIPR-SPEC-0079: #17348 states canonical_gap_id on JavaScript preview findings; this fixture's check.json gains that additive field after merging main (#17343)

Command:
`cargo xtask goldens bless typescript_node_test_mjs_repair_guidance --reason "..."`

Updated:
- `expected/check.json`
