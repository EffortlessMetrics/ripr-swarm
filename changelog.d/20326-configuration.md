<!-- section: Docs -->
- The configuration guide now lists which commands and formats honor
  `#[mutants::skip]` and which still report the owner, describes
  `ripr config show`, says the Bun UB profile needs `ripr doctor --verbose`,
  and corrects smaller flag, progress and severity statements. The
  cargo-mutants migration guide now says the gate does not honor
  `#[mutants::skip]` (#20326)
