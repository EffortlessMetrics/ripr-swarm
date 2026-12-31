# Golden output change: rust_adversarial_shared_error_variant_proximity

Reason:
RIPR-SPEC-0259 (#20742): the error-path next step no longer says "instead of only is_err()" when no listed test uses is_err(); wording only, class and stages unchanged

Command:
`cargo xtask goldens bless rust_adversarial_shared_error_variant_proximity --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
