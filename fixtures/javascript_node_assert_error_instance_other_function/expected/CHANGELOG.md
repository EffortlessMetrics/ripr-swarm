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
RIPR-SPEC-0243: rule 4 names a payload callback that does not call the edited function (#19535)

Command:
`cargo xtask goldens bless javascript_node_assert_error_instance_other_function --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_node_assert_error_instance_other_function (4)

Reason:
RIPR-SPEC-0243: the observation says the exact assertion checks a callback that does not call the edited function, and confidence reads the observation as unconfirmed (#6594)

Command:
`cargo xtask goldens bless javascript_node_assert_error_instance_other_function --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
