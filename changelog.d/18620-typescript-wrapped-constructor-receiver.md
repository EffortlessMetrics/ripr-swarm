<!-- section: Fixed -->
- TypeScript/JavaScript: a test receiver counts as a possible instance of the
  changed class only when its initializer is the construction itself
  (`const c = new Owner(...)`), a method call chained on it
  (`new Owner().with(3)`), or a conditional or logical arm of either. A
  construction passed to another call (`const c = store.add(new Owner())`) no
  longer relates the test to `Owner` or reports its method `exposed` (#18620).
