<!-- section: Fixed -->
- TypeScript and JavaScript checks now recognize when a string argument such
  as `'NO'` skips a change guarded by `coupon[0] === 'H'`. An unknown index
  or argument keeps its existing verdict (#18593).
