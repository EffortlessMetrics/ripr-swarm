# Golden Output Changes

## Pending — python_builtin_token_changed_sink (1)

Reason:
RIPR-SPEC-0238: a builtin name is not changed-sink identity (#19068)

Command:
`cargo xtask goldens bless python_builtin_token_changed_sink --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — python_builtin_token_changed_sink (2)

Reason:
RIPR-SPEC-0238: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless python_builtin_token_changed_sink --reason "..."`

Updated:
- `expected/human.txt`
