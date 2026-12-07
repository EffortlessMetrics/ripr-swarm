# Golden Output Changes

## Pending — rust_ident_metavariable_flags_vec_contains (1)

Reason:
RIPR-SPEC-0108: #11113 ident-metavariable macro self type rules out a Vec receiver

Command:
`cargo xtask goldens bless rust_ident_metavariable_flags_vec_contains --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`

## Pending — rust_ident_metavariable_flags_vec_contains (2)

Reason:
RIPR-SPEC-0108: formatting-only re-bless for PR #17185 (Evidence legend prints once after the top finding)

Command:
`cargo xtask goldens bless rust_ident_metavariable_flags_vec_contains --reason "..."`

Updated:
- `expected/human.txt`
