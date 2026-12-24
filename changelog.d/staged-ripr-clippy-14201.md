<!-- section: Internal / CI -->
- On a host with less than 24 GiB of memory, local `cargo xtask precommit`
  lints the `ripr` lib tests in four passes that together cover every test,
  instead of one 13 GB unit that a 15 GB container could not finish. Findings
  are judged across the passes, so the result matches the single-unit lint
  (#14201).
