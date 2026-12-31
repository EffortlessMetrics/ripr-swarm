<!-- section: Fixed -->
- TypeScript: a changed field write (`task.gone = true`) in a function that returns nothing no longer reads as noticed only because an exact assertion calls that function. It still counts when the test file names the field or other code of the module reads it. (#23392)
