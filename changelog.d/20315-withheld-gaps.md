<!-- section: Fixed -->
- A changed Rust line that review guidance cannot turn into a suggestion
  (an `*_unknown` or `opaque` seam, or a `ripr check` finding with no guidance
  entry) is now listed for manual review in `comments.json`, the job summary,
  the PR comment and the gate decision, instead of reading as a clean result.
  It never blocks the gate (#20315).
