<!-- section: Internal / CI -->
- The release controller can verify a reserved probe tag: `release-authority
  verify-probe` admits the live event and shows that every publication route
  refuses it, and `render-probe-consumed` prepares the closing record only after
  the tag is gone
  ([ripr#1501](https://github.com/EffortlessMetrics/ripr/issues/1501)).
