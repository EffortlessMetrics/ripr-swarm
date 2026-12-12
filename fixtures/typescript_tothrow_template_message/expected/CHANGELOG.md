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
