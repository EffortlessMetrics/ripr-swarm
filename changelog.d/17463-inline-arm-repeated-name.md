<!-- section: Fixed -->
- A changed arm of a one-line Rust tail `if` whose new value is a name
  that also appears elsewhere on the line (`if v > top { top } else { v }`
  to `if v > top { v } else { v }`) no longer reads
  `propagation_unknown`. ripr now records which arm changed, so a test
  that pins that arm is credited and a test that reaches only the other
  arm still shows the gap. SARIF results for such arms now point at the
  changed arm's column (#17463).
