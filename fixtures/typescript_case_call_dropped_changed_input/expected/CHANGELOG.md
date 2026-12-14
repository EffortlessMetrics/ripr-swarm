# Golden Output Changes

## Pending — typescript_case_call_dropped_changed_input (1)

Reason:
RIPR-SPEC-0243: #17985 rule 18 probes flags and strings and folds case and trim methods

Command:
`cargo xtask goldens bless typescript_case_call_dropped_changed_input --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_case_call_dropped_changed_input (2)

Reason:
RIPR-SPEC-0243: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_case_call_dropped_changed_input --reason "..."`

Updated:
- `expected/human.txt`
