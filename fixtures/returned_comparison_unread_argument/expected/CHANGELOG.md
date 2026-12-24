# Golden Output Changes

## Pending — returned_comparison_unread_argument (1)

Reason:
RIPR-SPEC-0108: a returned boundary comparison is not credited through an owner argument ripr does not read (#18858)

Command:
`cargo xtask goldens bless returned_comparison_unread_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — returned_comparison_unread_argument (2)

Reason:
RIPR-SPEC-0122: Hidden rows print their reason whole, and a gap row may name its test file (#20248)

Command:
`cargo xtask goldens bless returned_comparison_unread_argument --reason "..."`

Updated:
- `expected/human.txt`
