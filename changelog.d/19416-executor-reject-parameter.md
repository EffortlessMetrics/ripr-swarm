<!-- section: Fixed -->
- TypeScript preview no longer counts the `reject` parameter of a `Promise`
  executor as another place that can throw, so an exact error-message
  assertion on such an owner keeps its credit (#19416).
