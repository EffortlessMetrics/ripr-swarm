<!-- section: Changed -->
- An `infection_unknown` finding whose reach is not established (no test is
  seen calling the changed code) now shows at `note` instead of its configured
  `warning` in human output, GitHub annotations and SARIF, like the unconfirmed
  `weakly_exposed` and `reachable_unrevealed` findings. Its own next step
  already says tests cannot close it. JSON `severity` keeps the configured
  value (#18971).
