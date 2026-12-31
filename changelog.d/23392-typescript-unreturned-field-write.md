<!-- section: Fixed -->
- TypeScript: a changed field write (`task.gone = true`) in a function that returns nothing no longer reads as noticed only because an exact assertion calls that function. The test file must name the field. (#23392)
