# Golden Output Changes

## Pending — err_uncalled_closure_payload_control (1)

Reason:
RIPR-SPEC-0106: an error built in an uncalled closure is not the owner's exit (#18694)

Command:
`cargo xtask goldens bless err_uncalled_closure_payload_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_uncalled_closure_payload_control (2)

Reason:
RIPR-SPEC-0106: after #18690 the owner's exit pin is no longer cited as a strong oracle for the closure-built error; class stays propagation_unknown (#18694)

Command:
`cargo xtask goldens bless err_uncalled_closure_payload_control --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — err_uncalled_closure_payload_control (3)

Reason:
RIPR-SPEC-0106: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless err_uncalled_closure_payload_control --reason "..."`

Updated:
- `expected/human.txt`
