<!-- section: Fixed -->
- Non-constant whole-body direct-return tails (`format!`, `concat!`, whole-body
  `Ok(..)` and other current-path tails, admitted `Result::map` rewrites, and
  scalar early returns, including closed-guard literal returns) now ask the
  shared `owner_may_be_swapped` gate before crediting propagation when a `cfg`
  twin may run instead (#15198).
