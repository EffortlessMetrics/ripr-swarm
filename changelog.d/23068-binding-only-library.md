<!-- section: Fixed -->
- A changed Rust function in a PyO3, napi or other native library that only
  another language can call, in a package with no Rust tests, now points to the
  tests in that language even when the function is not exported itself, instead
  of asking for a co-located Rust test. (#23068)
