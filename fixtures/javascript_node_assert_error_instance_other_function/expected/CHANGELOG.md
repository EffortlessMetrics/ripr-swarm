# Golden Output Changes

## Pending — javascript_node_assert_error_instance_other_function (1)

Reason:
RIPR-SPEC-0243 rule 4: a built-in error instance payload whose callback calls another function gets no credit for the owner (#18876)

Command:
`cargo xtask goldens bless javascript_node_assert_error_instance_other_function --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — javascript_node_assert_error_instance_other_function (2)

Reason:
RIPR-SPEC-0243 rule 4: a built-in error instance payload whose callback calls another function gets no credit for the owner (#18876)

Command:
`cargo xtask goldens bless javascript_node_assert_error_instance_other_function --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — javascript_node_assert_error_instance_other_function (3)

Reason:
RIPR-SPEC-0243: a raw exact message assertion that does not separate the messages is an unconfirmed observation, not a missing exact oracle (#6594)

Command:
`cargo xtask goldens bless javascript_node_assert_error_instance_other_function --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
