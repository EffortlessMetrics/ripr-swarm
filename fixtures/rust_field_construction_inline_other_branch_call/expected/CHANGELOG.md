# Golden Output Changes

## Pending — rust_field_construction_inline_other_branch_call (1)

Reason:
RIPR-SPEC-0443: the literal call skips the edited initializer on the shared source line

Command:
`cargo xtask goldens bless rust_field_construction_inline_other_branch_call --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_field_construction_inline_other_branch_call (2)

Reason:
RIPR-SPEC-0443: retain both field and return explanations for the corpus

Command:
`cargo xtask goldens bless rust_field_construction_inline_other_branch_call --reason "..."`

Updated:
- `expected/human-full.txt`
