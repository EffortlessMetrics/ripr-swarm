# Golden Output Changes

## Pending — javascript_assert_throws_payload_owner_call_exposed (1)

Reason:
RIPR-SPEC-0243 and RIPR-SPEC-0108: error payload must wrap a call of the owner the test names (#18869)

Command:
`cargo xtask goldens bless javascript_assert_throws_payload_owner_call_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — javascript_assert_throws_payload_owner_call_exposed (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless javascript_assert_throws_payload_owner_call_exposed --reason "..."`

Updated:
- `expected/human.txt`
