# Golden Output Changes

## Pending — python_selector_empty_input_none_pin_no_exposed_credit (1)

Reason:
RIPR-SPEC-0028: #12954 an empty-input None check beside an integer pin keeps infection unknown

Command:
`cargo xtask goldens bless python_selector_empty_input_none_pin_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_selector_empty_input_none_pin_no_exposed_credit (2)

Reason:
RIPR-SPEC-0028: #12954 an empty-input None check beside an integer pin keeps infection unknown

Command:
`cargo xtask goldens bless python_selector_empty_input_none_pin_no_exposed_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_selector_empty_input_none_pin_no_exposed_credit (3)

Reason:
RIPR-SPEC-0028 #18100 J2: a direct `is None` call pin is now a strong exact oracle, so the evidence line cites it; the class stays infection_unknown

Command:
`cargo xtask goldens bless python_selector_empty_input_none_pin_no_exposed_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`
