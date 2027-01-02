<!-- section: Fixed -->
- Rust: a changed argument of `fetch_add`, `swap`, `mem::replace` or
  `Option::replace` is no longer credited to a test that checks only the first
  value the function returns. That value is from before the call, so it is the
  same on both versions (#23280).
