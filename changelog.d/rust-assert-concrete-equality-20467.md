<!-- section: Fixed -->

- `assert!(lhs == rhs)` against a concrete enum variant path, `None`, or a literal now reads as exact equality (`exact_value` / strong), matching `assert_eq!` (#20467).