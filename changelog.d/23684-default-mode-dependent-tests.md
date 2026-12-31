<!-- section: Fixed -->
- In the default mode, a Rust test in another crate of the workspace is found again when the workspace also holds a crate that does not depend on the changed one. It read as `no_static_path` before, while `--mode ready` found it. The default mode now also reads the crates that the dependent ones depend on, up to the same file limit as before. (#23684)
