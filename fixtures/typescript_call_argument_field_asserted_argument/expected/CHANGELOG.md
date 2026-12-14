# Golden Output Changes

## Pending — typescript_call_argument_field_asserted_argument (1)

Reason:
RIPR-SPEC-0098: a literal toHaveBeenCalledWith naming the new value keeps a call-argument field exposed (#17554)

Command:
`cargo xtask goldens bless typescript_call_argument_field_asserted_argument --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_call_argument_field_asserted_argument (2)

Reason:
RIPR-SPEC-0098: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_call_argument_field_asserted_argument --reason "..."`

Updated:
- `expected/human.txt`
