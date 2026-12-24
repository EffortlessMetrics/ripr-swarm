<!-- section: Fixed -->
- TypeScript preview: a changed line inside a labeled `if` arm
  (`out: if (vip) { return "vip"; }`) no longer reads `exposed` when every
  related test input leaves the guard untaken (for example an `it.each`
  table whose rows all pass a falsy `vip`); the unentered-guard reader now
  reads a statement label before a control head like the unlabeled guard,
  so the arm reads `reachable_unrevealed` and an entering test keeps
  `exposed` (#20152 case 4).
