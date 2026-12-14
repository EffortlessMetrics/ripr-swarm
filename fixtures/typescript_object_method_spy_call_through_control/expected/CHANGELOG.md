# Golden Output Changes

## Pending — typescript_object_method_spy_call_through_control (1)

Reason:
RIPR-SPEC-0243: new fixture for #17990, a replaced object-literal method is not credited and a call-through spy is

Command:
`cargo xtask goldens bless typescript_object_method_spy_call_through_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_object_method_spy_call_through_control (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_object_method_spy_call_through_control --reason "..."`

Updated:
- `expected/human.txt`
