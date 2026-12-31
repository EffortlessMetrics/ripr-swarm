# Golden output change: typescript_labeled_if_guard_unentered

Reason:
RIPR-SPEC-0243: no tested call enters the changed arm, so the exact assertion observes nothing of it

Command:
`cargo xtask goldens bless typescript_labeled_if_guard_unentered --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
