<!-- section: Fixed -->

- TypeScript rule 13 now adds a missing-evidence note when another test file reaches the owner through a helper or component, so weakly_exposed repair advice is not misleading; rule 13b still uses the broad other-test module walk (#22201).