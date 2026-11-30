<!-- section: Internal / CI -->
- Add `cargo xtask release-authority verify-ship-inputs` to bind a live release
  event to exact ship, request, catalog and selected provenance-policy bytes,
  preserving explicit nonclaims and refusing rebound or incomplete inputs.
  This reader does not publish or establish artifact custody
  ([ripr#1469](https://github.com/EffortlessMetrics/ripr/issues/1469)).
