<!-- section: Fixed -->
- `ripr check` no longer asks for boundary tests that already exist when a
  one-line receiver comparison changes its operator against a constant of the
  same file, such as `self.0 > KIB` to `self.0 >= KIB` with
  `pub const KIB: u64 = 1_024;`. A test that builds the receiver on the
  boundary (`ByteSize::b(1024).is_at_least_kib()`) now counts as the boundary
  input. An edit that both versions answer alike at the boundary (`>=` to
  `==`, `>` to `<`) is not credited by such a test (#9637).
