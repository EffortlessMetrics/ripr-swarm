# Golden Output Changes

## Pending — typescript_jest_testmatch_relative (1)

Reason:
RIPR-SPEC-0095: #18845 compare Jest relative and root-anchored testMatch globs

Command:
`ripr check --root fixtures/typescript_jest_testmatch_relative/input --diff fixtures/typescript_jest_testmatch_relative/diff.patch --mode fast` with the JSON, legend and human-full projections

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_jest_testmatch_relative (2)

Reason:
RIPR-SPEC-0095: #18845 re-render after merging main; the TypeScript renderer wording changed, the no_static_path class did not

Command:
`cargo xtask goldens bless typescript_jest_testmatch_relative --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
