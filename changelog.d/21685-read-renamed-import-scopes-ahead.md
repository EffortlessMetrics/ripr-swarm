<!-- section: Changed -->
- A one-shot run such as `ripr check` reads the name scopes of test files
  that rename an import on the worker pool instead of one file after
  another. On polkadot-sdk with four cores this pass of the workspace index
  took 1.3 s instead of 3.3 s; results are unchanged (#21685).
