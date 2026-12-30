<!-- section: Fixed -->
- Rust: a new method that only reads a field (`fn size(&self) -> u64 { self.size }`, `&self.name`, `self.0 * 2`) is no longer reported as a gap once a test pins its whole result (#21971).
