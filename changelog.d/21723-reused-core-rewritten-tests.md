<!-- section: Fixed -->
- A change in a large Rust workspace no longer reads `no_static_path` when
  its tests call the changed function through a renaming import
  (`use x::f as g;`) or assert through a local `macro_rules!` wrapper. The
  narrowed index was extended by rerunning every index pass over its own
  output, which dropped those tests or credited them twice (#21723).
