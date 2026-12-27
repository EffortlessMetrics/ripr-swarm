<!-- section: Internal / CI -->
- The extension workflow no longer builds a VSIX or writes to the GitHub Release.
  A read-only `release-vsix.yml` builds the release's one VSIX beforehand, and
  each marketplace publish requires those exact bytes on the Release. The VSIX
  looks for its server on the stable release first and then on the one release
  candidate it was built for, so both ship the same file
  ([ripr#1646](https://github.com/EffortlessMetrics/ripr/issues/1646)).
