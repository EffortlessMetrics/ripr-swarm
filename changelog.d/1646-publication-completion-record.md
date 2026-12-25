<!-- section: Internal / CI -->
- The release publication writers record a completed channel result on the
  authorization issue and read it back, so a finished authorization can only be
  verified afterwards. A crates.io rerun on a fresh runner verifies a finished
  package set and never uploads
  ([ripr#1646](https://github.com/EffortlessMetrics/ripr/issues/1646)).
