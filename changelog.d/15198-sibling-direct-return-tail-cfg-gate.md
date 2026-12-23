<!-- section: Fixed -->
- Non-constant whole-body direct-return tails (`format!`, `concat!`, whole-body
  tails of fixed value such as `Ok(2)` or `u32::MAX`, admitted `Result::map`
  rewrites, and scalar early returns, including closed-guard literal returns)
  now ask the shared `owner_may_be_swapped` gate before crediting propagation
  when a `cfg` twin may run instead. A tail that computes its value (`x + 1`)
  asks it only when the file holds a same-path twin (#15198).
