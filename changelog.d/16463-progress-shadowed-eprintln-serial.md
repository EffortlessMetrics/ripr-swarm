<!-- section: Internal / CI -->
- Serialized active stderr-owner registration in test builds so parallel
  `cli::progress` lib tests cannot steal the shadowed `eprintln!` route (#16463).