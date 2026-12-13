<!-- section: Fixed -->
- `ripr check` and the repo-gap gate now agree on a predicate's equality
  boundary when a test observes it through a helper, and when the seam's
  own pairing authority has already established the pairing. The
  history-preserving public import added a second, narrower reading of the
  same fact, so a pairing the discriminate stage had established was
  downgraded again to `same_test_pairing_missing` (#16016).
- The repo-seam path no longer keeps a second, chain-blind reading of "is a
  boundary oracle paired with the owner's boundary call?". Both of its
  refusals now read one chain-aware authority, so a wrapper that forwards
  the owner's result is read as paired instead of missing. The pairing
  refusal is a cross-check on a seam whose boundary activation is fully
  established: when the activation still misses a discriminator, that gap
  stays a missing discriminator instead of being replaced by a vaguer
  `same_test_pairing_missing` story (#16016).
- The editor diagnostic for a boundary seam whose test observes the owner's
  boundary call now reports the discriminate stage as discriminating again.
  The history-preserving public import had recorded the narrower pairing
  authority's weaker reading in the fixture's expected output (#16016).
- A widened (repair) seam-limit run no longer fails its compact prefill with
  "workspace cache inputs changed during compact prefill". The prefill
  compared the published repair key against the base key, which differ only
  in the encoded effective limit, and the compact family was therefore never
  published (#16016).
- A negated owner call now observes a predicate's equality boundary when the
  negation is proved value-preserving, matching the probe path the public
  import introduced (#13373). An unproved negation, a masked result and a
  nested result still lend no input, and `check` and the gate agree (#14487).
- A repeated reload of an externally rewritten file now retries an analysis
  that failed before it published. The reload's implied save was registered
  only while the document carried the divergent-buffer reason; once the
  reload's own reason moved to `saved_content_not_yet_analyzed` (#15316) a
  repeated reload no longer registered it, so an identical reload could not
  retry after an uncovered refresh failure (#9366) (#16016).
- A `.clone()` on the owner's result no longer counts as the owner's result
  when the workspace's own trait supplies that `clone`. A local trait can
  return something other than its receiver, so the call observes a value the
  owner never produced, and the seam stays weakly gripped (#16016).
