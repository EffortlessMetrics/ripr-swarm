# Golden output change: typescript_changed_constant_wrong_expected

Reason:
RIPR-SPEC-0027 #22431. At 11 both tests reach the changed comparison. Vitest fails on both versions because the expected string matches neither result and a plain string cannot settle a promise check. Keep both tests visible with a weak verdict and no guided repair.

Command:
`cargo xtask goldens bless typescript_changed_constant_wrong_expected --reason "..."`

Updated:
- `expected/check.json`
- `expected/human.txt`
- `expected/human-full.txt`
