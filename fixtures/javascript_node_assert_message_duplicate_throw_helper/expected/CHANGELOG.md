# Golden Output Changes

## Pending — javascript_node_assert_message_duplicate_throw (1)

Reason:
RIPR-SPEC-0243 rule 4: a message object credits only when no other throw in the owner can throw the pinned message (#18868)

Command:
`cargo xtask goldens bless javascript_node_assert_message_duplicate_throw --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_node_assert_message_duplicate_throw (2)

Reason:
RIPR-SPEC-0243: #17576 rewords the broad-error guidance for node:assert payloads; the reading is unchanged (weakly_exposed)

Command:
`cargo xtask goldens bless javascript_node_assert_message_duplicate_throw --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_node_assert_message_duplicate_throw_helper (3)

Reason:
RIPR-SPEC-0243: helper-thrown duplicate message withholds exposed credit (#18995)

Command:
`cargo xtask goldens bless javascript_node_assert_message_duplicate_throw_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_node_assert_message_duplicate_throw_helper (4)

Reason:
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless javascript_node_assert_message_duplicate_throw_helper --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
