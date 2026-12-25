<!-- section: Fixed -->
- A Rust test that calls the changed function through a forwarding wrapper and
  then hides the change, such as `assert_eq!(checkout(100).min(1), 1);`, no
  longer reads as exposed; it now reads like the direct call. Direct calls
  hidden behind a local, a cast or a rendered value (`let got =
  discount(100).min(1);`) no longer read as exposed either (#20202).
