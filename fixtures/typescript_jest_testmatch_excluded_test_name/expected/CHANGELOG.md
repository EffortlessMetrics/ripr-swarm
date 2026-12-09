# Golden Output Changes

## Pending — typescript_jest_testmatch_excluded_test_name (1)

Reason:
RIPR-SPEC-0085: #17556 a name-only test file a readable Jest testMatch excludes is production code; otherwise the skip is disclosed

Command:
`cargo xtask goldens bless typescript_jest_testmatch_excluded_test_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
