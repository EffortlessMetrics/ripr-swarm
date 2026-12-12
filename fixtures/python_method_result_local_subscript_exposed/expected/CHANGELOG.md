# Golden Output Changes

## Pending — python_method_result_local_subscript_exposed (1)

Reason:
RIPR-SPEC-0238: a local holding the method result on a bound receiver is the method's output (#17650)

Command:
`cargo xtask goldens bless python_method_result_local_subscript_exposed --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_method_result_local_subscript_exposed (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_method_result_local_subscript_exposed --reason "..."`

Updated:
- `expected/human.txt`
