<!-- section: Internal / CI -->
- The manual `Focused Tests` workflow takes a `runner` input, so the same
  package, filter and leg selection can run natively on `windows-latest` or
  `macos-latest` before the nightly advisory lanes compile a change there
  (#5427).
