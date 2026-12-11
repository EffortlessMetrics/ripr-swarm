<!-- section: Changed -->
- TypeScript: when a changed line sits inside a shape ripr cannot trace (a member-assigned function, a module-scope loop, an unextracted private member and similar), the limitation's recovery now says the line has no static finding and to run the tests that cover it, instead of "re-run after the adapter learns to extract the disclosed owner shape" (#17565).
