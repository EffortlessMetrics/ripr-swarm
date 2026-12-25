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
RIPR-SPEC-0088: one combined re-bless of five reviewed wording changes, so each fixture changes once: the no-related-test headline in plain words (#12907), sentence-separated annotations and static guard wording (#17342), the TypeScript gap id on every surface (#17796), the preview limits line that names no runner (#19729), JavaScript named in the withheld repair-start reason (#17731)

Command:
`cargo xtask goldens bless typescript_jest_testmatch_excluded_test_name --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
