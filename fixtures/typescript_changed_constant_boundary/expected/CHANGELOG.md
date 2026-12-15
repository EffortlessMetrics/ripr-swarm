# Golden Output Changes

## Pending — typescript_changed_constant_boundary (1)

Reason:
RIPR-SPEC-0027 (#18978): a constant-only comparison edit reads its discriminating input from both lines; a test only at the new constant is not exposed and the missing check names x == 5

Command:
`cargo xtask goldens bless typescript_changed_constant_boundary --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_changed_constant_boundary (2)

Reason:
RIPR-SPEC-0027: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_changed_constant_boundary --reason "..."`

Updated:
- `expected/human.txt`
