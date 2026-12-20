<!-- section: Fixed -->
- TypeScript preview strict-equality boundary evidence now preserves numeric
  kind, including through resolved constants, so a BigInt argument no longer
  receives a Number boundary's `exposed` credit while same-kind strict, mixed
  ordering, and loose-equality witnesses still relate; constant-only strict
  equality edits keep a concrete numeric repair input without reading the other
  literal end as a miss. Mixed numeric witnesses and repair-packet input reuse
  compare the values produced by JavaScript numeric conversion rather than
  decimal spellings, and signed-zero equality respellings name no boundary
  input (#19508).
