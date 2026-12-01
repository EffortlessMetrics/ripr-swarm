<!-- section: Internal / CI -->
- DocsGate uses zero dev-profile debug information for every Cargo phase, matching the existing required Rust consumers and the workspace test profile. Its commands, feature selections, scope inventory and complete checks remain unchanged; whole-job savings still require native measurement (#14644).
