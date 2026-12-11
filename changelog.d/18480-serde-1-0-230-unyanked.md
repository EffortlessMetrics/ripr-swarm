<!-- section: Security -->
- ripr now builds against serde 1.0.230 instead of the yanked serde 1.0.229,
  so the cargo-deny advisory lane no longer reports a yanked dependency for
  serde, serde_core and serde_derive (#18480).
