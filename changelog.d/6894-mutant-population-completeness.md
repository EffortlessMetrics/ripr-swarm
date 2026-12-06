<!-- section: Internal / CI -->
- `cargo xtask mutation-spot-check` now refuses a calibration whose runtime
  records do not exactly cover the independent cargo-mutants `mutants.json`
  population, so a merged duplicate or omitted record cannot silently shrink
  the scored denominator (#6894).
