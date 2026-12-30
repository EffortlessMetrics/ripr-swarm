# Golden output change: match_arm_proximity_other_function_not_credited

Reason:
RIPR-SPEC-0122: the next step for unread test inputs no longer says what `ripr.toml` does not support (#20306)

Command:
the sentence was removed from the stored files and their lines wrapped again; `cargo xtask goldens check` compares them with the output

Updated:
- `expected/check.json`
