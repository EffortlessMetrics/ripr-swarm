<!-- section: Fixed -->
- TypeScript/JavaScript: a test receiver counts as a possible instance of the
  changed class only when its initializer is the construction itself
  (`const c = new Owner(...)`), a method call chained on it
  (`new Owner().with(3)`), the first argument of `Object.assign`, `freeze` or
  `seal`, or a conditional or logical arm of these. A construction passed to
  another call (`const c = store.add(new Owner())`) no longer relates the test
  to `Owner` or reports its method `exposed` (#18620).
