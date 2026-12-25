# Golden Output Changes

## Pending — python_constructor_raise_argument_call_no_credit (1)

Reason:
RIPR-SPEC-0108: new fixture for #18220 review; constructor raise credit withheld when an argument call raises the expected error first

Command:
`cargo xtask goldens bless python_constructor_raise_argument_call_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — python_constructor_raise_argument_call_no_credit (2)

Reason:
RIPR-SPEC-0108: argument-call raise control for #18220 constructor raise credit

Command:
`cargo xtask goldens bless python_constructor_raise_argument_call_no_credit --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — python_constructor_raise_argument_call_no_credit (3)

Reason:
RIPR-SPEC-0122: Python verify confidence moves outside the executable Bash command for #17363.

Operation:
Scoped mechanical transformation of only the retired verify-confidence line; unrelated active wording migrations were not swept.

Updated:
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_constructor_raise_argument_call_no_credit (4)

Reason:
RIPR-SPEC-0028: #20225 the card and next step name the code that runs before the class build

Command:
`cargo xtask goldens bless python_constructor_raise_argument_call_no_credit --reason "..."`

Updated:
- `expected/human.txt`

## Pending — python_constructor_raise_argument_call_no_credit (5)

Reason:
RIPR-SPEC-0028: the card and next step say the exception assertion, which also fits a unittest test (#20225)

Command:
`cargo xtask goldens bless python_constructor_raise_argument_call_no_credit --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
