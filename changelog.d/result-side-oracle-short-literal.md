<!-- section: Fixed -->
- `ripr check` reads `assert!(f(10).is_err())` and `assert!(f(9).is_ok())` as checks of a changed guard in `f` whatever number the guard holds. Before, a test of both sides of `n >= 10` read as "not noticed" while the same test of `n >= 100` read as noticed, and adding an `is_ok()` or `assert_eq!` assertion could make a result worse (#21130).
