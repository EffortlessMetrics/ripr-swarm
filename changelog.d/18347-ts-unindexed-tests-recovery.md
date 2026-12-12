<!-- section: Changed -->
- TypeScript: when ripr cannot index some test registrations (for example template-literal `it(...)` titles or loop-built tests), the limitation's recovery now says "check the tests ripr could not index" (`inspect_unindexed_tests`) instead of the generic "inspect the failure", since nothing failed (#18347).
