<!-- section: Changed -->
- `ripr check` on a Rust workspace no longer repeats the assertion-macro
  rebinding scan on every analysis thread. Threads that ask the same
  question together now share one scan, and the questions nearly every
  finding asks first are read on the worker pool before classification
  starts. A warm `check` of a six-commit
  range in bevy (2,100 Rust files) went from about 8.0 s to 6.5 s with
  identical output (#21592).
