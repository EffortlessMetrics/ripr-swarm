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

## Pending — javascript_node_assert_message_duplicate_throw (3)

Reason:
RIPR-SPEC-0243 (#17972): a leading strict directive no longer hides the test's only call, so `parse('')` is seen to stop at the first guard and the changed throw is never entered (weakly_exposed to reachable_unrevealed)

Command:
`cargo xtask goldens bless javascript_node_assert_message_duplicate_throw --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_node_assert_message_duplicate_throw (4)

Reason:
RIPR-SPEC-0087: a proved CommonJS binding no longer reads unresolved, a refused one names its require, and a change no related call runs offers no packet (#20501)

Command:
`cargo xtask goldens bless javascript_node_assert_message_duplicate_throw --reason "..."`

Updated:
- `expected/check.json`
