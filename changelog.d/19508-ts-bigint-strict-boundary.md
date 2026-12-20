<!-- section: Fixed -->
- TypeScript preview strict-equality boundary evidence now preserves numeric
  kind, including through resolved constants, so a BigInt argument no longer
  receives a Number boundary's `exposed` credit while same-kind strict, mixed
  ordering, and loose-equality witnesses still relate; constant-only strict
  equality edits keep a concrete numeric repair input without reading the other
  literal end as a miss. Mixed numeric witnesses and repair-packet input reuse
  compare the values produced by JavaScript numeric conversion rather than
  decimal spellings, signed-zero equality respellings name no boundary input,
  loop-bound witnesses fail closed where binary64 stepping can skip an unsafe
  exact BigInt bound, object pins no longer read properties a spread or
  duplicate key overrides, and repair packets preserve strict-equality numeric
  kind for unpinned boundaries (#19508).
