# RIPR-SPEC-0243 addendum: a function that a test file hands to other code

**Rule 21b-2, extended (#23655).** A test file may give the changed function to
other code instead of calling it: `dayjs.extend(isBetween)`, `app.use(auth)`,
`createStore(reducer)`, `expect.extend({ toBeOdd })`. What it is handed to runs
it, and ripr does not follow that. When no test is related to the function, the
finding reads `static_unknown`, names the test file and says that it hands the
function on. The rule relates no test, credits no oracle and offers no repair.

The function counts as handed on when its import is an argument of a call or of
`new`, itself or directly in an object or a list there, in code that runs by
itself: at top level, in a suite, in a hook before the tests, or in a test whose
text checks something. A member of an imported namespace counts the same way
(`app.use(plugins.over)`). So does a function in the table of a suite whose
registration checks something: `it.each([[over, false]])(..)`,
`describe.each([over])(..)`, `for (const f of [over]) test(..)` and
`[over].forEach((f) => test(..))`. `vi.fn(over)`, `mockImplementation(over)`,
`over.call(..)`, `over.bind(..)` and `Reflect.apply(over, ..)` run it too. These
do not count:

- a call that only looks at the function or stands in for it: one on `expect`
  (other than `expect.extend`), an `assert`, `console`, `Object`, `sinon`,
  and on `jest` or `vi` other than those named above;
- a whole namespace (`app.use(plugins)`), a table that a variable holds, and a
  test whose text has no assertion word because a helper checks;
- a function that is declared or only given a name, a skipped test or suite, and
  a hook after the tests;
- a file that binds the import's name again in a function or a block, and one
  that mocks the function's module.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/caller_reach/handed_over.rs`
  (`handed_over`).
