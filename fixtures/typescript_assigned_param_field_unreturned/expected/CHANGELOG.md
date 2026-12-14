# Golden Output Changes

## Pending — typescript_assigned_param_field_unreturned (1)

Reason:
RIPR-SPEC-0098: #17555 a parameter field write the return does not carry is not observed by the return

Command:
`cargo xtask goldens bless typescript_assigned_param_field_unreturned --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_assigned_param_field_unreturned (2)

Reason:
RIPR-SPEC-0098: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_assigned_param_field_unreturned --reason "..."`

Updated:
- `expected/human.txt`
