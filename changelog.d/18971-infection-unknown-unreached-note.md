<!-- section: Changed -->
- An `infection_unknown` finding whose reach is not established (no test is
  seen calling the changed code) now shows at `note` instead of its configured
  `warning` in human output, GitHub annotations and SARIF, like the unconfirmed
  `weakly_exposed` and `reachable_unrevealed` findings. Its own next step
  already says tests cannot close it.
  Check JSON `severity` carries the same effective value (#18971, #17794).
