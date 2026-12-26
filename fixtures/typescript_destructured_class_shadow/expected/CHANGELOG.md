# Golden Output Changes

## Pending — typescript_destructured_class_shadow (1)

Reason:
RIPR-SPEC-0243: #20127 a class destructured in the test body shadows its import unless it loads the owner's module

Command:
`cargo xtask goldens bless typescript_destructured_class_shadow --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
