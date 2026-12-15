# Golden Output Changes

## Pending — typescript_symbol_key_direct_assertion (1)

Reason:
RIPR-SPEC-0248 rule 5: control, the symbol-keyed property asserted directly (#18938)

Command:
`cargo xtask goldens bless typescript_symbol_key_direct_assertion --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_symbol_key_direct_assertion (2)

Reason:
RIPR-SPEC-0248: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_symbol_key_direct_assertion --reason "..."`

Updated:
- `expected/human.txt`
