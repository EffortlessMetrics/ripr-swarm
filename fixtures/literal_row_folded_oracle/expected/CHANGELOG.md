# Golden Output Changes

## Pending — literal_row_folded_oracle (1)

Reason:
RIPR-SPEC-0197: literal-row honesty fixture for the evidence-promotion honesty corpus (#19523)

Command:
`cargo xtask goldens bless literal_row_folded_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — literal_row_folded_oracle (2)

Reason:
RIPR-SPEC-0197: literal-row honesty fixture for the evidence-promotion honesty corpus, adds the human-full golden (#19523)

Command:
`cargo xtask goldens bless literal_row_folded_oracle --reason "..."`

Updated:
- `expected/human-full.txt`

## Pending — literal_row_folded_oracle (3)

Reason:
RIPR-SPEC-0197: on current main the folded oracle reads as a weak check whose assertion reduces the owner value (no stub), instead of the earlier unpaired-boundary wording; class stays weakly_exposed (#19523)

Command:
`cargo xtask goldens bless literal_row_folded_oracle --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
