# Golden output change: multi_hunk_removed_line_wrong_target

Reason:
RIPR-SPEC-0157: a changed let read only on covered changed lines has no finding of its own (#21212)

Command:
`cargo xtask goldens bless multi_hunk_removed_line_wrong_target --reason "..."`

Updated:
- `expected/human.txt`
