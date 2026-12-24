# Golden Output Changes

## Pending — javascript_node_assert_message_distinct_throw (1)

Reason:
RIPR-SPEC-0243 rule 4: a message object credits only when no other throw in the owner can throw the pinned message (#18868)

Command:
`cargo xtask goldens bless javascript_node_assert_message_distinct_throw --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_node_assert_message_distinct_throw (2)

Reason:
RIPR-SPEC-0243 #17346. Describe observed `assert.*` checks without inferring a test runner.

Command:
`cargo xtask goldens bless javascript_node_assert_message_distinct_throw --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
