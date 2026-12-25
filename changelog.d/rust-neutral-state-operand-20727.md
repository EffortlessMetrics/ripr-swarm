<!-- section: Fixed -->
- Rust: a changed operator that makes no difference at zero (`idx * 64` to
  `idx / 64`) no longer reads `exposed` when `idx` is a local the method reads
  from `self`. ripr cannot see whether that value is zero in the test, and at
  zero the test passes on both versions. The credit stays when the expected
  value or the test's own struct literal shows that it is not zero. (#20727)
