# Golden output change: rust_from_str_renamed_facade

Reason:
RIPR-SPEC-0229 (#22397) records two moves that retarget an already passing parse. Both findings retain infection_unknown in JSON and full human output, independently checked by RIPR-SPEC-0108.

Command:
`cargo xtask goldens bless rust_from_str_renamed_facade --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
