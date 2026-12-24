# Golden Output Changes

## Pending — typescript_for_of_empty_const_argument (1)

Reason:
RIPR-SPEC-0243: #20152 unentered for-of shapes held in a const or under a braceless if

Command:
`cargo xtask goldens bless typescript_for_of_empty_const_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_for_of_empty_const_argument (2)

Reason:
RIPR-SPEC-0246: TypeScript unentered-guard notes say no related test statically reaches the changed line; GitHub annotation segments end with a period (#17342)

Command:
`cargo xtask goldens bless typescript_for_of_empty_const_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
