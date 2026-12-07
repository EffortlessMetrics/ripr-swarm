# Golden Output Changes

## Pending — python_sibling_raise_message_pattern_no_credit (1)

Reason:
RIPR-SPEC-0108: a message-only raise edit stays weakly_exposed when the only message pattern pins a sibling raise (#16972)

Command:
`cargo xtask goldens bless python_sibling_raise_message_pattern_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_sibling_raise_message_pattern_no_credit (2)

Reason:
RIPR-SPEC-0108: pin the full human output read by the honesty corpus expected_class assertion (#16972)

Command:
`cargo xtask goldens bless python_sibling_raise_message_pattern_no_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_sibling_raise_message_pattern_no_credit (3)

Reason:
RIPR-SPEC-0238: #12539 adds superseded_alignment_reason to check.json findings; formatting-only, class unchanged

Command:
`cargo xtask goldens bless python_sibling_raise_message_pattern_no_credit --reason "..."`

Updated:
- `expected/check.json`

## Pending — python_sibling_raise_message_pattern_no_credit (4)

Reason:
RIPR-SPEC-0238: hosted formatting-only re-bless (renderer prose drift; PR #17185 merge e38fcc5615e033a138a8ac1383232c29258a6900; run https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/47789628079); note: Evidence legend prints once after the top finding (DX default-output layout); re-bless after main merge e38fcc56

Command:
`cargo xtask goldens bless python_sibling_raise_message_pattern_no_credit --reason "..."`

Updated:
- `expected/human.txt`
