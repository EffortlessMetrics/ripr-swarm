# Golden Output Changes

## Pending — vec_index_first_element_zero_input_control (1)

Reason:
RIPR-SPEC-0197: a one-element vec index of a call reads as the bare call at a literal input where both versions agree (#18860)

Command:
`cargo xtask goldens bless vec_index_first_element_zero_input_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — vec_index_first_element_zero_input_control (2)

Reason:
RIPR-SPEC-0197: #19699 zero-factor reading. The control pins weight(0) for input * 2 -> input * 3; the literal zero is read through vec![..][0], so infection reads weak instead of yes. Class stays weakly_exposed.

Command:
`cargo xtask goldens bless vec_index_first_element_zero_input_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — vec_index_first_element_zero_input_control (3)

Reason:
RIPR-SPEC-0122: no stub block when repair finds the bound seam gripped whole (#19534)

Command:
`cargo xtask goldens bless vec_index_first_element_zero_input_control --reason "..."`

Updated:
- `expected/human.txt`
