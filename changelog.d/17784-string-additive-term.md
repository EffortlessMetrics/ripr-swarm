<!-- section: Fixed -->
- JavaScript and TypeScript: a change that only adds or drops a `+ ch` term
  is no longer read as "not shown to be non-zero" when the test passes a
  non-empty string for `ch`. `expect(wrap('a', '*')).toBe('*a')` now keeps
  its `exposed` reading for `return ch + str;` becoming
  `return ch + str + ch;`. An empty string, a numeric string and a
  non-literal argument still read `weakly_exposed` (#17784).
