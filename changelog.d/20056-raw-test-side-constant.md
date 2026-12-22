<!-- section: Fixed -->
- A Rust test-side constant spelled as a raw identifier
  (`const r#Beta: Kind = Kind::Alpha;`) now shadows the glob-imported
  variant `Beta` in match-arm selection, so `pick(Beta)` no longer credits
  the arm `Kind::Beta` would take and stays below `exposed` (#20056).
