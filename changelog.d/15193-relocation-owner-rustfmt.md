<!-- section: Internal / CI -->
- `mechanical_relocation.py apply` refuses an owner that rustfmt would reformat after the move, typically when the new `mod x;` joins a run of `mod` declarations that rustfmt re-sorts. Before, `cargo fmt --check` failed on the batch instead (#16630, #15193).
