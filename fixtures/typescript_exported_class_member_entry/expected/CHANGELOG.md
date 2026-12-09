# Golden Output Changes

## Pending — typescript_exported_class_member_entry (1)

Reason:
RIPR-SPEC-0243: #17560 a helper only an exported class constructor or getter calls reads static_unknown for tests that construct the class or read the getter, same-module and cross-module

Command:
`cargo xtask goldens bless typescript_exported_class_member_entry --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
