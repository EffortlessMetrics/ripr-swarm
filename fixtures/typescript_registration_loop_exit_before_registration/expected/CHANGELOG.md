# Golden Output Changes

## Pending — typescript_registration_loop_exit_before_registration (1)

Reason:
RIPR-SPEC-0243: #18939 a registration loop that the literal table does not prove is reached without credit

Command:
`cargo xtask goldens bless typescript_registration_loop_exit_before_registration --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_registration_loop_exit_before_registration (2)

Reason:
RIPR-SPEC-0001: formatting-only re-bless for main's #17714 limitation recovery wording (check these changes another way)

Command:
`cargo xtask goldens bless typescript_registration_loop_exit_before_registration --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_registration_loop_exit_before_registration (3)

Reason:
RIPR-SPEC-0122 #19440: the finding reads static_unknown and its Next step asks for a hand check, so the no-repair-start line ends with that hand check instead of asking for a stronger test; check.json unchanged

Command:
`cargo xtask goldens bless typescript_registration_loop_exit_before_registration --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_registration_loop_exit_before_registration (4)

Reason:
RIPR-SPEC-0088: runner-neutral preview card limits line (#19729)

Command:
`cargo xtask goldens bless typescript_registration_loop_exit_before_registration --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
