# Golden output change: field_match_unexecuted_assertion

Reason:
RIPR-SPEC-0197 and #21834: an assertion that never runs earns nothing in the surrounding code either, so the finding no longer reports conflicting evidence

Command:
`cargo xtask goldens bless field_match_unexecuted_assertion --reason "..."`

Updated:
- `expected/human.txt`
