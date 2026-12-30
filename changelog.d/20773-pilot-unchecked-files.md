<!-- section: Fixed -->
- `ripr pilot` no longer ends with "No gap was found, so there is no test to
  add" when production Rust source does not parse or was skipped only because
  its path looks generated. It names the files and says what to do.
  `pilot-summary.json` lists files that do not parse under
  `unparsed_rust_files`. (#20773)
