<!-- section: Fixed -->
- A Rust test that calls the changed function through a wrapper that only
  forwards it, and then hides the change (`checkout(100).min(1)`), no longer
  reads as exposed; it reads like the same test calling the function
  directly (#20202).
