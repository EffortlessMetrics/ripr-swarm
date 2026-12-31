<!-- section: Fixed -->
- TypeScript/JavaScript: a change behind a method no longer reads "no test path" when the tests get the object from a function of the package (`object({ .. }).cast(..)`, as in yup) or from an exported instance. ripr now names the test file and says it cannot tell. (#23638)
