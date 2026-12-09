<!-- section: Fixed -->
- A Rust `return_value` finding on a `bool` method whose whole tail is one
  `&&` or `||` chain over fields and calls (`self.major >= 1 &&
  self.pre.is_empty()`) now reads `exposed` when a test pins a call of the
  method at the chain's settled value (`assert_eq!(v.is_stable(), true)`,
  `assert!(v.is_stable())`, or a `let` of the call asserted on the next
  line). A call returns `true` from `&&` (or `false` from `||`) only after
  running every operand, so that pin observes the changed tail. A pin at
  the other value, an operand with a closure, macro or skipping
  combinator (including short-circuiting iterator calls such as `all` or
  `find`), and an edit that adds or drops a guard operand keep the finding
  below `exposed`, also when the same edit moves the method within its
  file or from another file (#17328).
