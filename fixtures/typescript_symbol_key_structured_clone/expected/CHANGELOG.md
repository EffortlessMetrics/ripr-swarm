# Golden Output Changes

## Pending — typescript_symbol_key_structured_clone (1)

Reason:
RIPR-SPEC-0248 rule 5: a symbol-keyed property asserted only through structuredClone (#18938)

Command:
`cargo xtask goldens bless typescript_symbol_key_structured_clone --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_symbol_key_structured_clone (2)

Reason:
RIPR-SPEC-0248: rule 5 review repair (#18938), reworded missing check and its own next step

Command:
`cargo xtask goldens bless typescript_symbol_key_structured_clone --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_symbol_key_structured_clone (3)

Reason:
RIPR-SPEC-0248: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_symbol_key_structured_clone --reason "..."`

Updated:
- `expected/human.txt`
