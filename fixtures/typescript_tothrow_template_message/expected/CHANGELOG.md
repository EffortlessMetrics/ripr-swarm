# Golden Output Changes

## Pending — typescript_tothrow_template_message (1)

Reason:
RIPR-SPEC-0097: #18987 a template literal with no substitution reads as its string in toThrow

Command:
`cargo xtask goldens bless typescript_tothrow_template_message --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_tothrow_template_message (2)

Reason:
RIPR-SPEC-0243 (#6594): the single literal in `toThrow` reads with high extraction confidence; the class is unchanged

Command:
`cargo xtask goldens bless typescript_tothrow_template_message --reason "..."`

Updated:
- `expected/check.json`

## Pending — typescript_tothrow_template_message (3)

Reason:
RIPR-SPEC-0122: the default screen lists removed lines once and puts the remainder under its rows (#20589)

Command:
`cargo xtask goldens bless typescript_tothrow_template_message --reason "..."`

Updated:
- `expected/human.txt`
