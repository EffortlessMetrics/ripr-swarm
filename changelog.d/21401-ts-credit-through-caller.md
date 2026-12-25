<!-- section: Fixed -->
- TypeScript: a change in a function that the tests reach only through an exported function of the same file now earns `exposed` when an exact assertion on that caller states what only one of the two versions returns (#21401). ripr runs the old and the new file on the tested call, so a caller that hides the change earns nothing.
