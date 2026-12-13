<!-- section: Fixed -->
- TypeScript: a React Testing Library query for exact rendered text
  (`screen.getByText("9+")`, `getByRole(..., { name: "Save" })`, `findBy*`)
  on a rendered component now counts as an exact check of a changed text the
  edit adds or removes, whether the test then uses `toBeInTheDocument()` or
  `toBe` on `.textContent`. A query for another branch's text, a regex, a
  `queryBy*` or `getAllBy*` query still reads `weakly_exposed`, and so does
  any test where something else could supply the text: an `aria-label` on the
  changed line, another component in the rendered tree or in the component, a
  `wrapper` or custom render helper, a setup-hook render, or a prop that is not
  a plain literal, a prop the component writes before returning, a
  `screen` or `render` that is not Testing Library's own, or props that skip
  the changed branch when another branch could render the same text. The
  assertion must also run unconditionally, and an element that joins text
  from several pieces, a name from `aria-labelledby` or another `return`
  in the component keeps the finding weak. A weak finding
  on a component's returned JSX now suggests a text query instead of comparing
  the returned element with `toBe` (#17571).
