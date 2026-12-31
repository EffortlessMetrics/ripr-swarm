# Golden output change: typescript_early_exit_taken_before_change

Reason:
RIPR-SPEC-0243: no tested call enters the changed arm, so the exact assertion observes nothing of it

Command:
`cargo xtask goldens bless typescript_early_exit_taken_before_change --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
