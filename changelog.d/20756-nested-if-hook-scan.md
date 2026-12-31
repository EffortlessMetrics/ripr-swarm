<!-- section: Fixed -->
- TypeScript: a test file with thousands of nested `if`s or loops no longer
  makes `ripr check` read the same statements again at every level when it
  looks for replaced setup hooks (#20756).
