<!-- section: Fixed -->
- **TypeScript**: a function that is used only inside `Ctor.prototype = { .. }` no longer reads "no test path" when a test calls that method. ripr names the test and says that it cannot tell. (#23666)
