<!-- section: Fixed -->
- Python: a call a test writes only in code that never runs (under `if False:`, or after an unconditional `return` or `raise`) no longer counts as a boundary input, so `positive(0)` in a dead branch no longer makes an `n > 0` to `n >= 0` edit read `exposed`. A branch whose condition ripr does not evaluate keeps its call (#19737).
