<!-- section: Changed -->
- `ripr check` is faster on large Rust workspaces with test-writing macros: looking up which file declares a module no longer reads the text of every file again for each module name. No finding changes (#11613).
