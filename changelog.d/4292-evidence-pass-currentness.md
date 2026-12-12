<!-- section: Internal / CI -->
- Test-target evidence checks each admitted file once per evidence pass and
  rechecks the set before results leave the pass, instead of a filesystem
  walk per seam and test pair, and `review-comments` streams its evidence
  windows instead of buffering the whole stage, keeping peak live payloads
  within the window width plus ten (#4292).
