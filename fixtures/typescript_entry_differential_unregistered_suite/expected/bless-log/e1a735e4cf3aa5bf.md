# Golden output change: typescript_entry_differential_unregistered_suite

Reason:
RIPR-SPEC-0243: the fixture's helper no longer calls Math.round, which this reading does not evaluate

Command:
`cargo xtask goldens bless typescript_entry_differential_unregistered_suite --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
