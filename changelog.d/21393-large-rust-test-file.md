<!-- section: Fixed -->
- `ripr check` on a Rust file with many tests reads the old version of the
  file once instead of twice or three times, and collects the type names the
  file binds once per run. No finding changes (#21393).
