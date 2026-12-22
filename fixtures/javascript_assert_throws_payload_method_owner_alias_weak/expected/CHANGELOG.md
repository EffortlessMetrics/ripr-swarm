# Golden Output Changes

## Pending — javascript_assert_throws_payload_method_owner_alias_weak (1)

Reason:
RIPR-SPEC-0243 and RIPR-SPEC-0108: a named-import alias is never a class method owner (#19528)

Command:
`cargo xtask goldens bless javascript_assert_throws_payload_method_owner_alias_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_assert_throws_payload_method_owner_alias_weak (2)

Reason:
RIPR-SPEC-0243: a raw exact message assertion that does not separate the messages is an unconfirmed observation, not a missing exact oracle (#6594)

Command:
`cargo xtask goldens bless javascript_assert_throws_payload_method_owner_alias_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
