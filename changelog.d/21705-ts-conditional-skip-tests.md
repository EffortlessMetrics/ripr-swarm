<!-- section: Fixed -->
- TypeScript and JavaScript: a `node:test` or Vitest test or suite registered
  with a computed skip option, such as `{ skip: isWindows }`, is linked to the
  code it calls. ripr used to treat it as always skipped and could report
  that no test reaches the function. Its assertions still earn no credit,
  because ripr cannot tell whether the test runs (#21705).
