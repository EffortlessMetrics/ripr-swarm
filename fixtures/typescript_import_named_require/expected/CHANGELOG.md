# Golden Output Changes

## Pending — typescript_import_named_require (1)

Reason:
RIPR-SPEC-0095: #10724 retain a finding beside an ES import named require

Command:
`ripr check --root fixtures/typescript_import_named_require/input --diff fixtures/typescript_import_named_require/diff.patch --mode fast` with the JSON, legend and human-full projections

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_import_named_require (2)

Reason:
RIPR-SPEC-0095: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless typescript_import_named_require --reason "..."`

Updated:
- `expected/human.txt`
