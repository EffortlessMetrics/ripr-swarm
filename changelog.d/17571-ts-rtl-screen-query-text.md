<!-- section: Fixed -->
- TypeScript: a React Testing Library query for exact rendered text
  (`screen.getByText("9+")`, `getByRole(..., { name: "Save" })`, `findBy*`)
  on a rendered component now counts as an exact check of a changed text the
  edit adds or removes, whether the test then uses `toBeInTheDocument()` or
  `toBe` on `.textContent`. A query for another branch's text, a regex, a
  `queryBy*` or `getAllBy*` query still reads `weakly_exposed`. A weak finding
  on a component's returned JSX now suggests a text query instead of comparing
  the returned element with `toBe` (#17571).
