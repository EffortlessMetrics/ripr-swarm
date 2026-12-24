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

## Pending — typescript_exported_class_member_entry (2)

Reason:
RIPR-SPEC-0243: drop the blank context line at the end of diff.patch so git diff --check passes; only the input identity hash moves

Command:
`cargo xtask goldens bless typescript_exported_class_member_entry --reason "..."`

Updated:
- `expected/check.json`

## Pending — typescript_exported_class_member_entry (3)

Reason:
RIPR-SPEC-0243 (#6594): the single literal in `toThrow` reads with high extraction confidence; the class is unchanged

Command:
`cargo xtask goldens bless typescript_exported_class_member_entry --reason "..."`

Updated:
- `expected/check.json`

## Pending — typescript_exported_class_member_entry (4)

Reason:
RIPR-SPEC-0122 #19440: the finding reads static_unknown and its Next step asks for a hand check, so the no-repair-start line ends with that hand check instead of asking for a stronger test; check.json unchanged

Command:
`cargo xtask goldens bless typescript_exported_class_member_entry --reason "..."`

Updated:
- `expected/human.txt`

## Pending — typescript_exported_class_member_entry (5)

Reason:
RIPR-SPEC-0122: Hidden rows print their reason whole, and a gap row may name its test file (#20248)

Command:
`cargo xtask goldens bless typescript_exported_class_member_entry --reason "..."`

Updated:
- `expected/human.txt`
