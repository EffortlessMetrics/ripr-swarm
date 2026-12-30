# Golden output change: member_reexport_foreign_trait_keeps_dispatch_allowance

Reason:
RIPR-SPEC-0122: the next step for unread test inputs no longer says what `ripr.toml` does not support (#20306)

Command:
the sentence was removed from the stored files and their lines wrapped again; `cargo xtask goldens check` compares them with the output

Updated:
- `expected/check.json`
- `expected/human-full.txt`
- `expected/human.txt`
