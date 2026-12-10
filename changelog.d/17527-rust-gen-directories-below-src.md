<!-- section: Fixed -->
- Rust: a `gen`, `generated` or `out` directory now marks generated code only
  below a `src` directory. Hand-written tests under `tests/gen/` and tool crates
  at paths like `tools/gen/` were silently skipped as generated, so a test that
  catches the change was ignored and the result depended on the directory the
  run started from (#17527).
