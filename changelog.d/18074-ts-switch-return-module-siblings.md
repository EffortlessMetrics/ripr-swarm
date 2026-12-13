<!-- section: Fixed -->
- TypeScript: the switch-return weak-oracle reading now holds when the owner's
  module also has comments, imports or other inert declarations. Before, any
  comment or sibling function above or below the owner turned it into
  `infection_unknown`. A statement that runs when the module loads still keeps
  the conservative reading (#18074).
