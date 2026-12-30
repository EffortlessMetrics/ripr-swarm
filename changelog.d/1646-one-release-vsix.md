<!-- section: Internal / CI -->
- The extension workflow no longer builds a VSIX or writes to the GitHub Release.
  A read-only `release-vsix.yml` builds the release's one VSIX beforehand, and
  each marketplace publish requires those exact bytes on the Release
  ([ripr#1646](https://github.com/EffortlessMetrics/ripr/issues/1646)).
