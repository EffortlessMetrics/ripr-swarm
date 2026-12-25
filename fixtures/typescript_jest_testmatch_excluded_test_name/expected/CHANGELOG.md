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

## Pending — typescript_jest_testmatch_excluded_test_name (2)

Reason:
RIPR-SPEC-0085: the Jest verify command carries --coverage=false after merging main's #17391 (#17346)

Command:
`cargo xtask goldens bless typescript_jest_testmatch_excluded_test_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human-full.txt`

## Pending — typescript_jest_testmatch_excluded_test_name (3)

Reason:
RIPR-SPEC-0087: a proved CommonJS binding no longer reads unresolved, a refused one names its require, and a change no related call runs offers no packet (#20501)

Command:
`cargo xtask goldens bless typescript_jest_testmatch_excluded_test_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
