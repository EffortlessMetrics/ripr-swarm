<!-- section: Fixed -->
- TypeScript: a related test can reach the changed code only through a
  same-module caller (or another path ripr stops on), while its assertion also
  compares against a computed value. The Safe next action now names that
  blocker. Before, it said to replace the expected value with a literal,
  which would change nothing (#20451).
