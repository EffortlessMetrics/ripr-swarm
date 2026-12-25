<!-- section: Fixed -->
- TypeScript preview: a `for...of` body that only scales the loop
  variable into an accumulator (`t += x * 2` becoming `t += x * 3`) no
  longer reads `exposed` when every related test array sums to the same
  total under both factors (for example `sum([0])`, where
  `0 * 2 === 0 * 3`); the new loop-scale reader sums each tested array
  literal under both factors, so the finding reads `weakly_exposed` and
  an array whose totals differ keeps `exposed` (#20152 case 1).
