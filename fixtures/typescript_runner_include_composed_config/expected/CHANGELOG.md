# Golden Output Changes

## Pending — typescript_runner_include_composed_config (1)

Reason:
RIPR-SPEC-0095: a composed runner config names no test files (#17866)

Command:
`cargo xtask goldens bless typescript_runner_include_composed_config --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_runner_include_composed_config (2)

Reason:
RIPR-SPEC-0095: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_runner_include_composed_config --reason "..."`

Updated:
- `expected/human.txt`
