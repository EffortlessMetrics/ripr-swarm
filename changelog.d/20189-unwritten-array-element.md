<!-- section: Fixed -->
- A Rust test that compares an array element the changed function's call did
  not fill, such as `let p = [owner(100, 100), 7]; assert_eq!(p[1], 7);`, no
  longer reads as exposed; it now reads like its tuple twin `p.1` (#20189).
