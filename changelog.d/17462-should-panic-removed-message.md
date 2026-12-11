<!-- section: Fixed -->
- Changing the message of a Rust `panic!` that a `#[should_panic(expected
  = "..")]` test pins no longer reads as a missing assertion with "add a
  meaningful assertion" advice. When the expected text was only in the old
  message, the finding is the named panic-outcome limitation, and the next
  step says the test expects a message this change removes (#17462).
