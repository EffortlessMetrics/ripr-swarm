<!-- section: Internal / CI -->
- On a host with less than 24 GiB of memory, local `cargo xtask precommit`
  lints the `ripr` lib tests in four passes that together cover every test,
  instead of one 13 GB unit that a 15 GB container could not finish. Findings
  are judged across the passes: one the single-unit lint would report is meant to
  fail the run, and one that cannot be settled fails it too. Hosted
  qualification still lints the whole unit and decides (#14201).
