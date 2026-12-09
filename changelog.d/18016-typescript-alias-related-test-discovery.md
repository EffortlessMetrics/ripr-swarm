<!-- section: Fixed -->
- TypeScript and JavaScript related-test discovery now lists tests registered
  through a top-level runner alias (`const testX = cond ? test.skip : test;`)
  and named cases that call the owner through a `const fn = mod.default` pick
  off an ES namespace import, and a pinned control shows an aliased barrel
  import receives the same boundary witness as the direct name (#18016).
  A conditional alias is credited without evaluating its condition, so
  `cond ? test.skip : test` registers whichever branch runs, consistent with
  the `skipIf` factories.
