<!-- section: Fixed -->
- A Rust `return_value` finding keeps its owner-result credit when the asserted
  local is only used in the body of a non-final match arm
  (`Some(_) => assert_eq!(amount, 90), None => {}`); the next arm's `=>` no
  longer reads as the local being a match-arm pattern binding. Real arm
  patterns (`Some(amount) =>`, `(Some(amount), other) =>`, guarded arms) still
  drop the name (#18365).
