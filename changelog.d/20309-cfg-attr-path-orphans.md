<!-- section: Fixed -->
- Rust: a test in a `src/` file that no module declaration names is no longer
  credited when the crate also has a module whose file a `cfg_attr` chooses,
  such as `#[cfg_attr(windows, path = "windows.rs")] mod imp;`. rustc never
  compiles that test, so the finding reads `no_static_path`, as it already did
  without the `cfg_attr` module. The files the `cfg_attr` can name keep their
  tests (#20309).
