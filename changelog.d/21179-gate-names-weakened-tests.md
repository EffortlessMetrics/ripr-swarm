<!-- section: Fixed -->
- `ripr gate check` no longer reads `pass` when a pull request only takes
  assertions out of Rust tests or weakens them. It exits 0 with `advisory` and
  names the tests that check less than before (#21179).
