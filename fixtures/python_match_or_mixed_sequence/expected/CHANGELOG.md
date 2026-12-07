# Golden Output Changes

## Pending — python_match_or_mixed_sequence (1)

Reason:
RIPR-SPEC-0260: a test exercising the retained sequence misses the removed literal (#16300)

Command:
`cargo xtask goldens bless python_match_or_mixed_sequence --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_match_or_mixed_sequence (2)

Reason:
RIPR-SPEC-0260: pin the full human verdict for the mixed sequence case (#16300)

Command:
`cargo xtask goldens bless python_match_or_mixed_sequence --reason "..."`

Updated:
- `expected/human-full.txt`
