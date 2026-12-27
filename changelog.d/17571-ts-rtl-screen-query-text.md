<!-- section: Fixed -->
- TypeScript: a React Testing Library query for exact rendered text
  (`screen.getByText("9+")`, `getByRole(..., { name: "Save" })`, awaited
  `findBy*`) on a rendered component now counts as an exact check of a
  changed text the edit adds or removes. It stays `weakly_exposed` whenever
  anything else could render or name that text (another branch, component,
  render helper, attribute, label or `return`), the props do not decide the
  changed branch, the test itself might rewrite the page, or the assertion
  might not run. A weak finding on returned JSX now suggests a text query
  instead of `toBe` on the element (#17571).
