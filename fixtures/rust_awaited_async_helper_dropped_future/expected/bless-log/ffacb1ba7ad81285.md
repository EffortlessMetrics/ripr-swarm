# Golden output change: rust_awaited_async_helper_dropped_future

Reason:
RIPR-SPEC-0197: main's missing-evidence wording (#12943) reaches this fixture; the class stays reachable_unrevealed

Command:
`cargo xtask goldens bless rust_awaited_async_helper_dropped_future --reason "..."`

Updated:
- `expected/human.txt`
