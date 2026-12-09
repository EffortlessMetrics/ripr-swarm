<!-- section: Fixed -->
- A Rust function whose whole body returns a unit enum variant
  (`Level::Trace`) changed to a sibling variant (`Level::Debug`) no longer
  stays `propagation_unknown`: when the enum is declared in the same file
  and derives `PartialEq` and `Debug`, the change reaches the returned value,
  so `assert_eq!(max_level(), Level::Debug)` reads `exposed` and the agent
  loop can finish with `verify=complete` (#15274).
