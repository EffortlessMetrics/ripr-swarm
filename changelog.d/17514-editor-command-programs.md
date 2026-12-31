<!-- section: Security -->
- The language server offers a verify or receipt command from a report file only
  when it is a Cargo test run, `cargo xtask`, a supported test runner or a `ripr`
  command whose paths stay in the workspace. It no longer offers other Cargo
  commands, such as `cargo install`, or a `--config` option (#17514).
