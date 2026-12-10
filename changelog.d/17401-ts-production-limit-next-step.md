<!-- section: Changed -->
- TypeScript findings held back by a limit in the changed code (call target chosen at run time, reflection, decorators, unfollowed imports) now say a test change cannot clear the limit and ask for a manual check of the existing tests, instead of asking for a test that may already exist (#17401).
