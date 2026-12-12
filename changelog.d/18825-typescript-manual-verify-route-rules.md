<!-- section: Fixed -->
- The manual verify route printed for a TypeScript or JavaScript gap now
  states the rules `ripr agent verify` enforces on it: save both check files
  inside the root, pass the finding's `canonical_gap_id` from the saved file
  (the check screen prints no `Gap ID` line for these findings), and expect a refusal
  when the saved analysis is incomplete, in which case the route ends at the
  hand-written test and the project's own test run. Before, following the
  route hit each rule as an unexplained refusal (#18825).
