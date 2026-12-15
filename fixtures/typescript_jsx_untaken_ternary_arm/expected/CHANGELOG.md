# Golden Output Changes

## Pending — typescript_jsx_untaken_ternary_arm (1)

Reason:
RIPR-SPEC-0243: #18263 JSX ternary arm no related render selects

Command:
`cargo xtask goldens bless typescript_jsx_untaken_ternary_arm --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — typescript_jsx_untaken_ternary_arm (2)

Reason:
RIPR-SPEC-0243: say the changed JSX arm never renders, not that the line never runs (#18263)

Command:
`cargo xtask goldens bless typescript_jsx_untaken_ternary_arm --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_jsx_untaken_ternary_arm (3)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_jsx_untaken_ternary_arm --reason "..."`

Updated:
- `expected/human.txt`
