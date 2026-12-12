<!-- section: Fixed -->
- TypeScript/JavaScript: a test receiver counts as a possible instance of the
  changed class only when its initializer is the construction itself
  (`const c = new Owner(...)`) or a conditional or logical arm of it. A
  construction passed to another call (`const c = store.add(new Owner())`) or
  chained into one no longer relates the test to `Owner` or reports its
  method `exposed` (#18620).
