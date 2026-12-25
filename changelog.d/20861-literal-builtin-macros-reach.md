<!-- section: Fixed -->
- A Rust function that nothing calls now reads `no_static_path` instead of
  `weakly_exposed` when the only nearby tests use `cfg!`, `line!`, `column!`,
  `file!`, `module_path!`, `option_env!` or `include_bytes!`. The workspace
  must not rebind the name: a user macro of the same name, or a
  path-qualified call, still keeps reach undecided (#20861).
