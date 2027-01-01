<!-- section: Fixed -->
- Rust no longer credits a check of the returned value for a change to a
  different array element or an unused integer argument. For example, when
  `first` simply returns its first parameter, a check of `first(x, x * 3)`
  cannot see the product in the result (#23718).
