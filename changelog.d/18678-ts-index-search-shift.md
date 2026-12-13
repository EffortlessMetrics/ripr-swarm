<!-- section: Fixed -->
- TypeScript/JavaScript preview: a leading or middle element added to an array searched by `.indexOf(...)`, `.lastIndexOf(...)`, `.findIndex(...)` or `.findLastIndex(...)` keeps `exposed` when an exact assertion checks the returned position, because the new element shifts every later index (#18678).
