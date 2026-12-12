# Golden Output Changes

## Pending — typescript_object_key_added_sibling_read (1)

Reason:
RIPR-SPEC-0243: rule 24 key-level edits; an untouched-field read does not witness an added key (#18007)

Command:
`cargo xtask goldens bless typescript_object_key_added_sibling_read --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`

## Pending — typescript_object_key_added_sibling_read (2)

Reason:
RIPR-SPEC-0088: #17796 a TypeScript preview gap id is named on human, GitHub and SARIF as in check JSON

Command:
`cargo xtask goldens bless typescript_object_key_added_sibling_read --reason "..."`

Updated:
- `expected/human.txt`
- `expected/human-full.txt`
