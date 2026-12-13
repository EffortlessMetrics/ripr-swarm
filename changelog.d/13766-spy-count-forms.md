<!-- section: Fixed -->
- TypeScript: Sinon `spy.args.length` and Jasmine `spy.calls.count()` now read
  as call counts, so a changed argument of the counted call reads
  `weakly_exposed` instead of falsely `exposed`, matching `spy.callCount`
  (#13766).
