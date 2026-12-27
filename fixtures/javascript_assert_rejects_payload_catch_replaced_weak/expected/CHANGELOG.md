# Golden Output Changes

## Pending — javascript_assert_rejects_payload_catch_replaced_weak (1)

Reason:
RIPR-SPEC-0243: rule 4 reads a rejection-forwarding chain (#19528)

Command:
`cargo xtask goldens bless javascript_assert_rejects_payload_catch_replaced_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_assert_rejects_payload_catch_replaced_weak (2)

Reason:
RIPR-SPEC-0243 rule 4 (#19535): callback-mismatch missing/advice; related-test oracle remains exact_error_variant strong

Command:
`cargo xtask goldens bless javascript_assert_rejects_payload_catch_replaced_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_assert_rejects_payload_catch_replaced_weak (3)

Reason:
RIPR-SPEC-0243: the observation says the exact assertion checks a callback that does not call the edited function, and confidence reads the observation as unconfirmed (#6594)

Command:
`cargo xtask goldens bless javascript_assert_rejects_payload_catch_replaced_weak --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
