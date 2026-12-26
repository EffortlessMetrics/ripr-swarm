<!-- section: Changed -->
- `ripr check` on a Rust workspace no longer repeats the assertion-macro
  rebinding scan on every analysis thread. Each requested name set is scanned
  once per run, and the sets nearly every finding asks for are read on the
  worker pool before classification starts. A warm `check` of a six-commit
  range in bevy (2,100 Rust files) went from about 8.0 s to 6.5 s with
  identical output (#21592).
