<!-- section: Fixed -->
- A changed Rust trait default no longer gets direct owner credit from a call
  that runs an override when the test names a local after the method
  (`let area = s.area();`) or calls through an indexed or field `dyn Trait`
  receiver (`v[0].area()`) (#15752).
