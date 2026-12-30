# RIPR-SPEC-0243 addendum: tests inside Angular's zone wrappers

It follows rule 24 of [RIPR-SPEC-0243](../RIPR-SPEC-0243-typescript-oracle-and-reach-rules.md).

**Rule 24b. A callback inside `fakeAsync(..)` or `waitForAsync(..)` is the
test's body (#22426).** `it('charges', fakeAsync(() => { .. }))` reads as
`it('charges', () => { .. })`, and so do hooks. All of this must hold:

1. the wrapper is the import of `fakeAsync`, `waitForAsync` or its older name
   `async` from `@angular/core/testing`, under any local name, and the file
   binds that name once;
2. its only argument is an arrow function or a function expression written
   there, and the call stands where a test or hook registration takes its
   callback (`it`, `test`, `beforeEach` and the like, also `it.only` and
   `it.each`, with or without a timeout after it);
3. the function has no parameter. In an `it.each` table a `fakeAsync` callback
   may take the row;
4. a `fakeAsync` callback is not `async`: what follows an `await` may never run
   there, and the test still passes.

Any other wrapper, such as `fakeAsync(inject([Users], (users) => ..))`, keeps
its weaker reading.

Not seen: a `waitForAsync` callback that awaits a promise which never settles.
Angular waits for pending tasks and not for that promise, so the rest of the
callback does not run and the test passes.
