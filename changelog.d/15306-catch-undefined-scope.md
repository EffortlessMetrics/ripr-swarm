<!-- section: Fixed -->
- TypeScript preview can identify an untested literal return arm when a separate
  catch clause binds `undefined`. An explicit return of the caught value still
  withholds that conclusion (#15306).
