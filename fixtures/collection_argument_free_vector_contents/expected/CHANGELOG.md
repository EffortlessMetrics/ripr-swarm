# Golden Output Changes

## Pending — collection_argument_free_vector_contents (1)

Reason:
RIPR-SPEC-0351 #17496 records exact contents of the vector passed to the free function and the independent replacement control.

Command:
`cargo xtask goldens bless collection_argument_free_vector_contents --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — collection_argument_free_vector_contents (2)

Reason:
RIPR-SPEC-0351: formatting-only re-bless; a run that prints the Evidence terms legend no longer also prints the rerun-with-legend pointer (#17342)

Command:
`cargo xtask goldens bless collection_argument_free_vector_contents --reason "..."`

Updated:
- `expected/human.txt`
