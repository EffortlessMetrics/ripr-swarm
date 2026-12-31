<!-- section: Changed -->
- `ripr check` repeats faster on large Rust workspaces: the stored search for macros that redefine a standard name is reused for every set of files a check looks at, not only the first. No finding changes (#11613).
