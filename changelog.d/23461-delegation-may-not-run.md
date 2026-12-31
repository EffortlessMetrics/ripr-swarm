<!-- section: Fixed -->
- Rust: a public method that can leave by `?` or `return` before it delegates to
  the crate-private function of its own name (`eval::min_version(self.guard()?)`)
  no longer reads the change as `no_static_path`. The tests calling the method
  are listed, reach and propagation read unknown, and the evidence says that the
  delegating call may not run. Such a finding is never `exposed` (#23461).
