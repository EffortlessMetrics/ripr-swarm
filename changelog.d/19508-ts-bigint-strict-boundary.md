<!-- section: Fixed -->
- TypeScript preview strict-equality boundary evidence now preserves numeric
  kind, so a BigInt argument no longer receives a Number boundary's `exposed`
  credit while same-kind strict, mixed ordering, and loose-equality witnesses
  still relate (#19508).
