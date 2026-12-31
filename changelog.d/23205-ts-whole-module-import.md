<!-- section: Fixed -->
- TypeScript preview: a test that imports a whole module
  (`import * as sizes from "./m"`) and calls `sizes.total(..)` earns `exposed`
  for a change in a helper behind `total` when its check holds on the changed
  code alone. It read `static_unknown` before (#23205).
