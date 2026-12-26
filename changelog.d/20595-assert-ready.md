<!-- section: Fixed -->
- Rust: `tokio_test::assert_ready!(task.poll())` no longer hides the assertions
  of its test. An exact comparison of the ready value, such as
  `assert_eq!(assert_ready!(task.poll()), false)` beside
  `let mut task = task::spawn(f(10));`, can read `exposed`; before, ripr asked
  for a test that is already there (`reachable_unrevealed`) (#20595).
